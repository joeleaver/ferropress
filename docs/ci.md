# CI and how work lands

Work lands on `develop`. `main` only ever moves by **promotion**: a fast-forward to
a `develop` commit whose full test run passed. So every commit on `main` is one that
was tested as it is, and nobody waits on the slow checks to merge a PR.

```
feature branch ──PR (per-PR tier)──▶ develop ──push (landing tier, posts `landing`)
                                        │
                                        └──promotion: git push origin <sha>:main──▶ main ──tag──▶ release
```

## The three tiers

| Tier | Runs | What | Required where |
|---|---|---|---|
| **Per PR** | every pull request into `develop` | `gates`, `test`, `admin-wasm` | `ci-pass` on `develop` |
| **Landing** | every push to `develop`; pull requests into `main`; a manual dispatch; a release | the per-PR jobs plus `remote-conformance` | the `landing` status on `main` |
| **Release** | a `v*` tag (`release.yml`), and nightly on `develop` (`repro.yml`) | reproducible double build, glibc check, archive smoke test on Debian | `release.yml` publishes only if they pass |

All of it is in `.github/workflows/`; `ci.yml` holds both the per-PR and the landing
tier, and its header says which job does what.

- **`gates`**: `cargo fmt` (workspace and xtask), the xtask lints
  (`dep-graph-lint`, `no-consumer-names-lint`, `wasm-bindgen-version-lint`), xtask's
  own clippy and tests, `cargo build -p ferropress-core` (the zero-upstream
  portability leg), `cargo clippy --workspace --all-targets`, and the wasm32 crates
  outside the workspace: the islands (clippy, host tests, `build-islands`) and the
  reference plugins (clippy).
- **`test`**: builds the reference plugins, then `cargo nextest run --workspace`.
  This includes the embedded half of the store conformance suite and the tests that
  load the built plugins.
- **`admin-wasm`**: the admin wasm workspace (`crates/Cargo.toml`): fmt, clippy for
  wasm32 and the host, its tests, and `build-admin`.
- **`remote-conformance`** (landing only): the store conformance suite, the
  stored-theme scenarios and store selection's plugin-port wiring against a real
  `rhypedb-server` at the pinned rev, with
  real vector search. It needs the server built (minutes when its cache key
  changes), so it stays a job of its own and off the per-PR tier.
- **`ci-pass`**: the summary. It fails unless every job of the run's tier
  succeeded; it reads each job's result, because GitHub counts a skipped check as
  passing. On a landing run for `develop` or `main` it then posts the commit status
  **`landing`** (`success`, or `failure` if a job failed; nothing if the run was
  cancelled by a newer push).

A run needs at most four runners: they are shared with every other repository on
the account, so each job also waits for one. Every job says `runs-on:
ubuntu-latest`; retargeting CI at other runners means changing those lines.

**Caches** (the build caches, the `rhypedb-server` binary and the embedding model) are
written only by landing runs on `develop`. Pull requests, dispatched runs and release
runs read `develop`'s caches (it is the default branch) and write none.

## Landing a change

1. Branch from `develop` (the default branch, so new branches and worktrees start
   there) and open the PR into `develop`.
2. Before pushing, run the cheap checks and the tests of what you changed: `cargo
   check` / `cargo clippy`, the tests of the crates you changed and of the crates
   that depend on them. Don't run the whole workspace locally; the landing run
   does that.
3. If you changed the remote store (`ferropress-store-remote`, the conformance
   suite's remote cases, or the rhypedb pin), run the landing tier on your branch
   before merging: `gh workflow run ci.yml --ref <branch>`. A dispatched run posts
   no `landing` status.
4. Once the PR is reviewed and `ci-pass` is green, merge it into `develop`. The
   author's CI watch ends there.

`develop` is protected: changes only through PRs whose `ci-pass` (from the GitHub
Actions app) succeeded, no force-pushes or deletion, enforced on admins too. PRs need
not be up to date with `develop` to merge: the landing run tests the merged result.

## Watching `develop`, and promotion

The master session watches `develop`. After a merge lands, find that push's run and
watch it to the end:

```sh
gh run list --branch develop --event push --limit 1 --json databaseId,headSha
gh run watch <run-id> --exit-status -i 60
```

A newer push cancels the older run (`concurrency`), so while merges come in quickly,
one run covers several of them; if the watched run ends `cancelled`, watch the newer
one.

**Promote** whenever `develop` is green and has something worth shipping: at least
daily while work is landing, and always before a release. Promotion fast-forwards
`main` to a `develop` commit that carries a successful `landing` status:

```sh
git fetch origin
git push origin <sha>:main
```

The push fails unless it is a fast-forward, and `main`'s protection refuses any
commit without `landing` = `success` posted by the GitHub Actions app, so a commit
that only had the per-PR tier (or a status posted by hand) can't reach `main`.
Nothing else moves `main`: no PRs from feature branches, no direct commits.

`main` is protected: the required check is the `landing` status pinned to the
GitHub Actions app, a PR into it must be up to date with it, no force-pushes or
deletion, enforced on admins too. No job in any workflow may be named `landing`: a
check run of that name from the same app would satisfy the protection too.

Promotion only ever pushes commits that are on `develop`. The protection can't tell
a real landing run from a workflow edited to post `landing` without testing: a PR
from a branch in this repository runs its own version of `ci.yml`. So review every
change to `.github/workflows/` for what it posts, and never push a PR's head, or
any commit not on `develop`, to `main`.

To check both protections (the required check and the app it is pinned to, whether
admins are held to it, force-pushes and deletion), from a checkout of this
repository (`gh` fills in `{owner}/{repo}` from it):

```sh
for b in main develop; do
  gh api "repos/{owner}/{repo}/branches/$b/protection" --jq "{branch: \"$b\",
    checks: .required_status_checks.checks, strict: .required_status_checks.strict,
    admins: .enforce_admins.enabled, pr_required: (.required_pull_request_reviews != null),
    force_pushes: .allow_force_pushes.enabled, deletions: .allow_deletions.enabled}"
done
```

`main` should require `landing` from app 15368 (GitHub Actions), with `strict` true
and `pr_required` false (promotion is a push); `develop` should require `ci-pass`
from the same app, with `pr_required` true and `strict` false. Both: `admins` true,
`force_pushes` and `deletions` false.

## A red `develop` stops the line

When a landing run fails, find the merge that broke it, from the failing tests or by
running the landing tier on the merges in between. A dispatch takes a branch, not a
commit, so push a scratch branch at each one (`git push origin <sha>:refs/heads/bisect/<sha>`),
run `gh workflow run ci.yml --ref bisect/<sha>`, and delete the branch afterwards. Revert it at once with `git revert -m 1 <merge>` on a
branch, through a PR into `develop` that merges as soon as its `ci-pass` is green,
and send the failure to the merge's author, who fixes it in a new PR. Don't fix
forward on a red `develop` while others keep merging on top of it. No direct pushes,
even for a revert.

## An urgent fix for what's live

It still goes through `develop` and promotion. If `develop` can't be promoted in
time, open a PR into `main` from a branch off `main`, in this repository (a fork's
run has a read-only token and can't post `landing`). A PR into `main` runs the
landing tier itself and posts `landing` on its head; `main`'s protection also
requires the PR to be up to date with `main`. Merge it when green, then merge `main`
back into `develop` through a PR, so the next promotion is a fast-forward again.
Never open a PR from `develop` into `main` in place of promotion: its merge commit
is not on `develop`, so every later promotion would stop being a fast-forward.

## Releases

Releases are cut from `main` (see [releases.md](releases.md)): promote first, then
tag. `release.yml` checks that the tagged commit is on `main`, runs the whole landing
tier on it again, and builds, checks and publishes the archive.
