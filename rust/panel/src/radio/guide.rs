//! Read only the current programme. All times are Unix seconds or Hong Kong local time.
use super::stations::{METRO, RTHK, STATIONS};
use serde_json::Value;
use std::time::Duration;

pub(super) struct Show {
    pub title: String,
    pub end: i64,
}

fn show(title: &str, end: i64) -> Option<Show> {
    let title = html_escape::decode_html_entities(title)
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(100)
        .collect::<String>();
    let title = title.trim();
    (!title.is_empty()).then(|| Show {
        title: title.to_owned(),
        end,
    })
}

fn between<'a>(text: &'a str, marker: &str, end: char) -> Option<&'a str> {
    Some(text.split_once(marker)?.1.split_once(end)?.0)
}

fn seconds(time: &str) -> Option<i64> {
    let time = time.trim().replace(':', "");
    if time.len() != 4 || !time.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let hhmm = time.parse::<i64>().ok()?;
    (hhmm == 2400 || (hhmm < 2400 && hhmm % 100 < 60))
        .then_some(hhmm / 100 * 3600 + hhmm % 100 * 60)
}

fn window(times: &str, now: i64, epoch: Option<i64>) -> Option<i64> {
    let (start, end) = times.split_once('-')?;
    let start = seconds(start)?;
    let length = (seconds(end)? - start).rem_euclid(86400);
    let elapsed = (now + 8 * 3600 - start).rem_euclid(86400);
    if elapsed >= length || epoch.is_some_and(|ts| ts != now - elapsed) {
        return None;
    }
    Some(now - elapsed + length)
}

fn array(text: &str, marker: &str) -> Option<Vec<Value>> {
    let rest = text.split_once(marker)?.1;
    serde_json::Deserializer::from_str(rest)
        .into_iter()
        .next()?
        .ok()
}

fn current(page: &str, channel: &str, text: &str, now: i64) -> Option<Show> {
    match page {
        RTHK => {
            let section = text
                .split_once(&format!("id=\"scroll{channel}\""))?
                .1
                .split("id=\"scroll")
                .next()?;
            section
                .split("data-id=\"programme_")
                .skip(1)
                .find_map(|block| {
                    let epoch = block.split_once('"')?.0.parse().ok()?;
                    let times = between(block, "class=\"radTime\">", '<')?;
                    let end = window(times, now, Some(epoch))?;
                    show(between(block, "title=\"", '"')?, end)
                })
        }
        METRO => {
            let block = text
                .split_once(&format!("href=\"{channel}.aspx\" class=\"btn-live\">"))?
                .1
                .split_once("</a>")?
                .0;
            let times = between(block, "class=\"btn-live__time\">", '<')?;
            show(
                between(block, "class=\"btn-live__title\">", '<')?,
                window(times, now, None)?,
            )
        }
        _ => {
            let slots = array(text, "\"timetableList\":")?;
            slots.iter().find_map(|slot| {
                let end = slot["end_ts"].as_i64()?;
                if now < slot["start_ts"].as_i64()? || now >= end {
                    return None;
                }
                show(slot["program_name"].as_str()?, end)
            })
        }
    }
}

fn download(page: &str) -> Option<String> {
    // Respect the HTTPS route on desktops that also set a general SOCKS proxy.
    let proxy = match ureq::Proxy::try_from_env() {
        Some(default) if !default.is_no_proxy(&page.parse().ok()?) => {
            let https = ["https_proxy", "HTTPS_PROXY"]
                .into_iter()
                .filter_map(|key| std::env::var(key).ok())
                .find(|url| !url.is_empty());
            let route = match https {
                Some(url) => ureq::Proxy::new(&url).ok()?,
                None => default,
            };
            match route.protocol() {
                ureq::ProxyProtocol::Http | ureq::ProxyProtocol::Https => Some(route),
                _ => return None,
            }
        }
        _ => None,
    };
    let agent = ureq::Agent::config_builder()
        .proxy(proxy)
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(9)))
        .timeout_connect(Some(Duration::from_secs(5)))
        .user_agent("PickleDE Radio")
        .accept_encoding("identity")
        .build()
        .new_agent();
    let mut response = agent.get(page).header("Accept", "text/html").call().ok()?;
    if response.status() != 200 {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .ok()
}

pub(super) fn fetch(page: &str) -> Vec<(usize, Show)> {
    let Some(text) = download(page) else {
        return vec![];
    };
    let now = glib::real_time() / 1_000_000;
    STATIONS
        .iter()
        .enumerate()
        .filter_map(|(i, station)| {
            let (source, channel) = station.guide?;
            if source != page {
                return None;
            }
            Some((i, current(page, channel, &text, now)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rthk_requires_the_right_channel_and_date() {
        let page = r#"<div id="scrollradio1"><div data-id="programme_0">
        <div class="radTime">08:00-08:30</div><a title="News &amp; Weather"></a>
        <div id="scrollradio2"></div>"#;
        let show = current(RTHK, "radio1", page, 300).unwrap();
        assert_eq!(show.title, "News & Weather");
        assert_eq!(show.end, 1800);
        assert!(current(RTHK, "radio2", page, 300).is_none());
        assert!(current(RTHK, "radio1", page, 86400).is_none());
    }

    #[test]
    fn metro_times_wrap_at_hong_kong_midnight_and_expire_on_time() {
        let page = r#"<a href="LiveMF.aspx" class="btn-live">
        <span class="btn-live__title">Late show</span>
        <span class="btn-live__time">2300 - 0100</span></a>"#;
        assert_eq!(
            current(METRO, "LiveMF", page, 16 * 3600).unwrap().end,
            17 * 3600
        );
        assert!(current(METRO, "LiveMF", page, 17 * 3600).is_none());
        assert!(window("2960 - 1100", 0, None).is_none());
    }

    #[test]
    fn commercial_radio_uses_the_current_slot_only() {
        let page =
            r#""timetableList":[{"start_ts":90,"end_ts":110,"program_name":"Live"}],"other":true"#;
        assert_eq!(current("881", "", page, 90).unwrap().title, "Live");
        assert!(current("881", "", page, 110).is_none());
        assert!(current("881", "", "not a schedule", 100).is_none());
    }

    #[test]
    fn external_titles_are_bounded_plain_text() {
        assert!(show(" \u{202e}\r\n ", 1).is_none());
        assert_eq!(
            show(&"台".repeat(300), 1).unwrap().title.chars().count(),
            100
        );
    }
}
