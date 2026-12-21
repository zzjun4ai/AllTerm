use std::sync::atomic::{AtomicBool, Ordering};

static LANG_EN: AtomicBool = AtomicBool::new(false);

pub fn set_language(lang: &str) {
    LANG_EN.store(lang == "en", Ordering::Relaxed);
}

pub fn is_en() -> bool {
    LANG_EN.load(Ordering::Relaxed)
}

#[inline]
pub fn tr(zh: &'static str, en: &'static str) -> &'static str {
    if is_en() {
        en
    } else {
        zh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_between_chinese_and_english() {
        set_language("zh");
        assert!(!is_en());
        assert_eq!(tr("设置", "Settings"), "设置");
        set_language("en");
        assert!(is_en());
        assert_eq!(tr("设置", "Settings"), "Settings");
        set_language("zh");
    }
}
