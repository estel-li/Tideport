pub fn bytes(n: u64) -> String {
    let mut number = n as f64;
    let mut unit = 0;
    while unit < 5 && number >= 1024.0 {
        unit += 1;
        number /= 1024.0;
    }
    let suffix = ["B", "KB", "MB", "GB", "TB", "PB"][unit];
    if unit < 2 {
        format!("{number:.0} {suffix}")
    } else {
        format!("{number:.1} {suffix}")
    }
}

pub fn age(seconds: i64) -> String {
    match seconds {
        ..60 => "刚刚".into(),
        60..3600 => format!("{} 分钟前", seconds / 60),
        3600..86400 => format!("{} 小时前", seconds / 3600),
        _ => format!("{} 天前", seconds / 86400),
    }
}

pub fn quality(title: &str) -> &'static str {
    let s = title.to_lowercase();
    if s.contains("4320") || s.contains("8k") {
        "8K"
    } else if s.contains("2160") || s.contains("4k") {
        "4K"
    } else if s.contains("1080") {
        "1080p"
    } else if s.contains("720") {
        "720p"
    } else {
        ""
    }
}

#[test]
fn formats() {
    assert_eq!(bytes(0), "0 B");
    assert_eq!(bytes(1536 * 1024), "1.5 MB");
    assert_eq!(age(-1), "刚刚");
    assert_eq!(age(3600), "1 小时前");
    assert_eq!(quality("Test.2160P"), "4K");
}
