//! Short relative times for menu rows ("2h ago").

/// Relative age of `ts` (unix seconds) at `now`.
pub fn ago(ts: i64, now: i64) -> String {
    let secs = (now - ts).max(0);
    match secs {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86_400 => format!("{}h ago", secs / 3600),
        86_400..1_209_600 => format!("{}d ago", secs / 86_400),
        1_209_600..5_184_000 => format!("{}w ago", secs / 604_800),
        5_184_000..63_072_000 => format!("{}mo ago", secs / 2_592_000),
        _ => format!("{}y ago", secs / 31_536_000),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn relative_ages() {
        assert_eq!(super::ago(0, 30), "just now");
        assert_eq!(super::ago(0, 7_200), "2h ago");
        assert_eq!(super::ago(0, 3 * 86_400), "3d ago");
    }
}
