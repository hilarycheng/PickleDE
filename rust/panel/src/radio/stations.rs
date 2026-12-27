//! Hong Kong AM and FM broadcasters and their official players.
//! Programme feeds can supply display text only.
pub(super) struct Station {
    pub name: &'static str,
    pub stream: Option<&'static str>,
    pub web: &'static str,
    pub guide: Option<(&'static str, &'static str)>,
}

const fn live(name: &'static str, stream: &'static str, web: &'static str) -> Station {
    Station {
        name,
        stream: Some(stream),
        web,
        guide: None,
    }
}

impl Station {
    const fn with_guide(mut self, page: &'static str, channel: &'static str) -> Self {
        self.guide = Some((page, channel));
        self
    }
}

pub(super) const RTHK: &str = "https://www.rthk.hk/radio";
pub(super) const METRO: &str = "https://www.metroradio.com.hk/superhome/";

const fn commercial(name: &'static str, web: &'static str) -> Station {
    Station {
        name,
        stream: None,
        web,
        guide: Some((web, "timetableList")),
    }
}

#[rustfmt::skip]
pub(super) const STATIONS: &[Station] = &[
    live("港台第一台", "https://rthkradio1-live.akamaized.net/hls/live/2035313/radio1/master.m3u8",
        "https://www.rthk.hk/radio/radio1").with_guide(RTHK, "radio1"),
    live("港台第二台", "https://rthkradio2-live.akamaized.net/hls/live/2040078/radio2/master.m3u8",
        "https://www.rthk.hk/radio/radio2").with_guide(RTHK, "radio2"),
    live("港台第三台", "https://rthkradio3-live.akamaized.net/hls/live/2040079/radio3/master.m3u8",
        "https://www.rthk.hk/radio/radio3").with_guide(RTHK, "radio3"),
    live("港台第四台", "https://rthkradio4-live.akamaized.net/hls/live/2040080/radio4/master.m3u8",
        "https://www.rthk.hk/radio/radio4").with_guide(RTHK, "radio4"),
    live("港台第五台", "https://rthkradio5-live.akamaized.net/hls/live/2040081/radio5/master.m3u8",
        "https://www.rthk.hk/radio/radio5").with_guide(RTHK, "radio5"),
    live("港台第六台・香港之聲", "https://rthkradiocnrhk-live.akamaized.net/hls/live/2046111/radiocnrhk/master.m3u8",
        "https://www.rthk.hk/radio/radiocnrhk").with_guide(RTHK, "radiocnrhk"),
    live("港台普通話台", "https://rthkradiopth-live.akamaized.net/hls/live/2040082/radiopth/master.m3u8",
        "https://www.rthk.hk/radio/pth").with_guide(RTHK, "pth"),
    live("港台第八台・大灣區之聲", "https://rthkradiocmgrgb-live.akamaized.net/hls/live/2046112/radiocmgrgb/master.m3u8",
        "https://www.rthk.hk/radio/radiocmgrgb").with_guide(RTHK, "radiocmgrgb"),
    live("新城財經台", "https://1716664847.rsc.cdn77.org/1716664847/index.m3u8",
        "https://www.metroradio.com.hk/superhome/LiveMF.aspx").with_guide(METRO, "LiveMF"),
    live("新城知訊台", "https://1603884249.rsc.cdn77.org/1603884249/index.m3u8",
        "https://www.metroradio.com.hk/superhome/Live997.aspx").with_guide(METRO, "Live997"),
    live("Metro Plus AM1044", "https://1946218710.rsc.cdn77.org/1946218710/index.m3u8",
        "https://www.metroradio.com.hk/superhome/LivePlus.aspx").with_guide(METRO, "LivePlus"),
    commercial("商台雷霆 881", "https://www.881903.com/live/881"),
    commercial("商台叱咤 903", "https://www.881903.com/live/903"),
    commercial("商台豁達 AM864", "https://www.881903.com/live/864"),
];
