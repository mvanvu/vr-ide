//! Short size text for the cleanup log, notices and views.

/// Short size text for the log and the notice.
pub fn size_label(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut u = 0;
    // Moves up at the rounded 1000 so the label never grows past "999.9 GiB" (9 cells).
    while (v * 10.0).round() / 10.0 >= 1000.0 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", UNITS[u])
}

#[cfg(test)]
mod tests {
    use super::size_label;

    #[test]
    fn size_labels_are_short() {
        assert_eq!(size_label(0), "0 B");
        assert_eq!(size_label(1536), "1.5 KiB");
        assert_eq!(size_label(5 << 20), "5.0 MiB");
        assert_eq!(size_label(3 << 30), "3.0 GiB");
        assert_eq!(size_label(999 << 30), "999.0 GiB");
        assert_eq!(size_label(1000 << 30), "1.0 TiB");
        assert_eq!(size_label((1 << 40) + (1 << 39)), "1.5 TiB");
        assert_eq!(
            size_label((1 << 30) * 1023 + (1 << 30) * 99 / 100),
            "1.0 TiB"
        );
        assert_eq!(size_label(1000 << 20), "1.0 GiB");
    }
}
