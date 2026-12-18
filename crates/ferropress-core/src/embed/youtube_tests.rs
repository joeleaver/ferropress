use super::*;

const ID: &str = "dQw4w9WgXcQ";

fn frame(url: &str) -> Option<String> {
    youtube_video(url).map(|v| v.frame_src())
}

#[test]
fn every_page_form_is_the_same_video() {
    let want = Some(format!("https://www.youtube-nocookie.com/embed/{ID}"));
    for url in [
        format!("https://www.youtube.com/watch?v={ID}"),
        format!("https://youtube.com/watch?v={ID}"),
        format!("https://m.youtube.com/watch?v={ID}"),
        format!("http://www.youtube.com/watch?v={ID}"),
        format!("//www.youtube.com/watch?v={ID}"),
        format!("https://www.youtube.com/watch?feature=share&v={ID}&list=PL123&si=abc"),
        format!("https://youtu.be/{ID}"),
        format!("https://youtu.be/{ID}?si=tracking"),
        format!("https://www.youtube.com/embed/{ID}"),
        format!("https://www.youtube.com/embed/{ID}?rel=0&autoplay=1"),
        format!("https://www.youtube-nocookie.com/embed/{ID}"),
        format!("https://youtube-nocookie.com/embed/{ID}/"),
        format!("https://www.youtube.com/shorts/{ID}"),
        format!("https://m.youtube.com/shorts/{ID}/"),
        format!("https://www.youtube.com/live/{ID}?feature=share"),
        format!("  https://WWW.YouTube.com/watch?v={ID}  "),
    ] {
        assert_eq!(frame(&url), want, "{url}");
    }
}

#[test]
fn a_start_time_is_kept_in_seconds() {
    for (url, start) in [
        (format!("https://youtu.be/{ID}?t=90"), 90),
        (format!("https://youtu.be/{ID}?t=90s"), 90),
        (format!("https://www.youtube.com/watch?v={ID}&t=1m30s"), 90),
        (
            format!("https://www.youtube.com/watch?v={ID}&t=1h2m3s"),
            3723,
        ),
        (format!("https://www.youtube.com/watch?v={ID}&t=2m"), 120),
        (format!("https://www.youtube.com/watch?v={ID}&t=1h"), 3600),
        (format!("https://www.youtube.com/embed/{ID}?start=42"), 42),
        (format!("https://www.youtube.com/watch?v={ID}#t=1m5s"), 65),
        // The first time given wins, and the query's over the fragment's.
        (format!("https://youtu.be/{ID}?start=5&t=9#t=7"), 5),
    ] {
        let video = youtube_video(&url).unwrap();
        assert_eq!(video.start(), Some(start), "{url}");
        assert_eq!(
            video.frame_src(),
            format!("https://www.youtube-nocookie.com/embed/{ID}?start={start}")
        );
    }
}

#[test]
fn a_time_that_does_not_read_is_dropped_and_the_video_kept() {
    for t in [
        "",
        "0",
        "0s",
        "abc",
        "1m1h",
        "1s1s",
        "1x",
        "m",
        "1m30",
        "-5",
        "%22%3E",
        "99999999999",
        "4294967295h",
    ] {
        let url = format!("https://youtu.be/{ID}?t={t}");
        let video = youtube_video(&url).unwrap_or_else(|| panic!("{url}"));
        assert_eq!(video.start(), None, "{url}");
        assert_eq!(video.id(), ID);
    }
}

#[test]
fn the_id_is_exactly_eleven_url_safe_characters() {
    for url in [
        "https://www.youtube.com/watch?v=",
        "https://www.youtube.com/watch?v=dQw4w9WgXc",
        "https://www.youtube.com/watch?v=dQw4w9WgXcQQ",
        "https://www.youtube.com/watch?v=dQw4w9WgX%22",
        "https://www.youtube.com/watch?v=dQw4w9WgX.Q",
        "https://www.youtube.com/watch?v=dQw4w9WgXc%C3%A9",
        "https://youtu.be/dQw4w9WgX%3CQ",
        "https://youtu.be/",
        "https://www.youtube.com/watch",
        "https://www.youtube.com/watch?list=PL123",
        // Not videos, though they have an id's shape.
        "https://www.youtube.com/embed/videoseries?list=PL123",
        "https://www.youtube.com/embed/live_stream?channel=UC123",
    ] {
        assert_eq!(youtube_video(url), None, "{url}");
    }
    // The first `v` is the video; a second can't replace it.
    assert_eq!(
        youtube_video(&format!(
            "https://www.youtube.com/watch?v={ID}&v=AAAAAAAAAAA"
        ))
        .unwrap()
        .id(),
        ID
    );
    // `-` and `_` are part of the alphabet.
    assert_eq!(
        youtube_video("https://youtu.be/a-b_c-d_e-f").unwrap().id(),
        "a-b_c-d_e-f"
    );
}

#[test]
fn only_youtubes_hosts_and_video_paths() {
    for url in [
        format!("https://www.youtube.com.example.net/watch?v={ID}"),
        format!("https://evilyoutube.com/watch?v={ID}"),
        format!("https://youtube.com.evil/watch?v={ID}"),
        format!("https://music.youtube.com/watch?v={ID}"),
        format!("https://www.youtu.be/{ID}"),
        format!("https://youtu.be.example.net/{ID}"),
        format!("https://youtube-nocookie.com/watch?v={ID}"),
        format!("https://www.youtube-nocookie.com/shorts/{ID}"),
        format!("https://www.youtube.com:8443/watch?v={ID}"),
        format!("https://user@www.youtube.com/watch?v={ID}"),
        format!("https://www.youtube.com/watch/{ID}"),
        format!("https://www.youtube.com/v/{ID}"),
        format!("https://www.youtube.com/embed/{ID}/extra"),
        format!("https://www.youtube.com/embed//{ID}"),
        format!("https://youtu.be/{ID}/extra"),
        format!("https://www.youtube.com/channel/{ID}"),
        format!("https://www.youtube.com/@someone?v={ID}"),
        format!("https://www.youtube.com/?v={ID}"),
        format!("javascript:alert(1)//www.youtube.com/watch?v={ID}"),
        format!("ftp://www.youtube.com/watch?v={ID}"),
        format!("www.youtube.com/watch?v={ID}"),
        format!("/watch?v={ID}"),
    ] {
        assert_eq!(youtube_video(&url), None, "{url}");
    }
}

#[test]
fn the_frame_carries_nothing_else_of_the_stored_url() {
    let video = youtube_video(&format!(
        "https://www.youtube.com/watch?v={ID}&t=10&autoplay=1&x=%22%3E%3Cscript%3E#frag"
    ))
    .unwrap();
    assert_eq!(
        video.frame_src(),
        format!("https://www.youtube-nocookie.com/embed/{ID}?start=10")
    );
}
