# Form webhooks

A form's **webhook** action posts each submission to a URL you choose: an automation service,
a small serverless function, your own backend. This page is for whoever writes that receiver, and
for the operator running the server. The design is in [`design/forms.md`](design/forms.md),
section 4.

## What arrives

Ferropress stores a submission first, then delivers it to each of the form's actions from a
durable queue. Your receiver gets one `POST` per submission:

```http
POST /your/path HTTP/1.1
Content-Type: application/json
Ferropress-Delivery: 0193b7c2-…:a1
Ferropress-Signature: t=1765735331,v1=5f0c…
```

```json
{
  "type": "form.submission",
  "delivery": "0193b7c2-…:a1",
  "attempt": 1,
  "form": {"uuid": "0193…", "title": "Newsletter sign-up"},
  "submission": {
    "uuid": "0193b7c2-…",
    "created_at": "2026-12-14T18:02:11Z",
    "verdict": "ok",
    "source_path": "/blog/some-post",
    "fields": [{"name": "email", "label": "Your email", "type": "email"}],
    "values": {"email": "reader@example.org"}
  }
}
```

- `fields` is the form as it was when the reader submitted it, so labels match what they saw even
  if the form has changed since.
- `verdict` is `ok`, or `suspect` for an action set to run on suspect submissions. Spam never
  reaches a webhook unless the owner marks it not spam, which releases it as it was.
- **`Ferropress-Delivery` is the idempotency key.** A delivery can arrive more than once (a
  timeout after your receiver had already acted, say). Store the keys you've handled and ignore a
  repeat.

## Verifying the signature

When the action is created, Ferropress shows its secret once: 64 hex characters. The
signature is `HMAC-SHA256` keyed with **that string's bytes** (as shown, not hex-decoded), over
`"<t>.<raw body>"`. Check it over the raw body before parsing it, compare in constant time,
and refuse a `t` more than 5 minutes old:

```python
import hashlib, hmac, time

def verify(secret: str, header: str, body: bytes) -> bool:
    parts = dict(p.split("=", 1) for p in header.split(","))
    t = int(parts["t"])
    if abs(time.time() - t) > 300:
        return False
    mac = hmac.new(secret.encode(), f"{t}.".encode() + body, hashlib.sha256).hexdigest()
    return hmac.compare_digest(mac, parts["v1"])
```

```js
import { createHmac, timingSafeEqual } from "node:crypto";

function verify(secret, header, body /* Buffer */) {
  const parts = Object.fromEntries(header.split(",").map((p) => p.split(/=(.*)/s).slice(0, 2)));
  const t = Number(parts.t);
  if (Math.abs(Date.now() / 1000 - t) > 300) return false;
  const mac = createHmac("sha256", secret).update(`${t}.`).update(body).digest("hex");
  return mac.length === parts.v1.length && timingSafeEqual(Buffer.from(mac), Buffer.from(parts.v1));
}
```

## How to answer

| Your answer | What Ferropress does |
|---|---|
| `2xx` | Done. |
| `408`, `429`, `5xx`, a timeout (10 s), a refused connection, a TLS error | Retries later. `Retry-After` on `429` or `503` is honoured, up to a day. |
| Any other status, `3xx` included | Fails at once. Redirects are never followed. |

Retries back off: 30 s, 2 min, 10 min, 1 h, 6 h, then daily, for 9 attempts over about 3½
days. After the last, or after a failure, the delivery is **dead**: the owner sees it in the
form's Actions tab and can retry it. Each delivery keeps a log of its last 10 attempts (time,
status, a short note); your response body's first 200 characters go in it, so don't echo
anything secret there.

## Operating the server

Webhooks go only to public addresses, over `https`. The server resolves the host, checks
**every** address it resolves to, then connects to the checked address itself, so a name
that later resolves elsewhere (DNS rebinding) can't redirect a delivery.

| Flag (env) | Effect |
|---|---|
| `--form-webhook-allow-private` (`FERROPRESS_FORM_WEBHOOK_ALLOW_PRIVATE=true`) | Allows loopback, private (`10/8`, `172.16/12`, `192.168/16`), shared (`100.64/10`) and unique-local (`fc00::/7`) targets, for an intranet receiver. |
| `--form-webhook-http-host <host>` (`FERROPRESS_FORM_WEBHOOK_HTTP_HOSTS=a,b`) | Allows plain `http` to that host. Repeat for more. |

Always blocked, whatever the flags: link-local (`169.254/16`, `fe80::/10`), cloud metadata
addresses (`169.254.169.254`, `100.100.100.200`, `192.0.0.192`, `168.63.129.16`,
`fd00:ec2::254`), local-use NAT64 (`64:ff9b:1::/48`), multicast,
broadcast, unspecified, documentation and reserved ranges. An IPv6 address carrying an IPv4
one (mapped, NAT64, 6to4) is judged by the IPv4 address it carries. URLs with a user name or
password are refused.

**The server secret.** Webhook secrets, like plugin secrets, are stored encrypted under a key
derived from `FERROPRESS_ADMIN_SECRET`. Without it the server delivers nothing and says so at
start. If you change it, stored secrets no longer open: each webhook's deliveries wait (retrying)
until its secret is rotated in the Actions tab and the receiver is given the new one.

**Retention.** Submissions are deleted by an hourly sweep (and one at start) when the form's
retention runs out: 180 days unless the form says otherwise, spam after 7 days, and never while
a delivery is still pending or running.
