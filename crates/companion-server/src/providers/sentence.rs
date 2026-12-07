/// 流式按句切分器：将 VLM 逐字吐出的 TextDelta 尽快切为短句送 TTS 并发抢跑，同时剥离 Markdown 符号
#[derive(Default)]
pub struct SentenceSplitter {
    buf: String,
}

impl SentenceSplitter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 喂入新到的流式增量，返回已准备好的可播报完整短句列表
    pub fn push_delta(&mut self, delta: &str) -> Vec<String> {
        let mut ready = Vec::new();
        for ch in delta.chars() {
            self.buf.push(ch);
            let strong_break = matches!(ch, '。' | '！' | '？' | '；' | '\n' | '!' | '?' | ';');
            let soft_break = matches!(ch, '，' | ',' | '、') && self.buf.chars().count() >= 14;
            if strong_break || soft_break {
                if let Some(clean) = self.take_clean() {
                    ready.push(clean);
                }
            }
        }
        ready
    }

    /// 流结束时吐出剩余尾句
    pub fn finish(&mut self) -> Option<String> {
        self.take_clean()
    }

    fn take_clean(&mut self) -> Option<String> {
        let raw = std::mem::take(&mut self.buf);
        let cleaned = sanitize_for_tts(&raw);
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned)
        }
    }
}

pub fn is_emoji_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x200D             // Zero Width Joiner
        | 0x20E3           // Combining Enclosing Keycap
        | 0xFE0E..=0xFE0F  // Variation Selectors
        | 0x231A..=0x231B
        | 0x23E9..=0x23FA
        | 0x25AA..=0x25FE
        | 0x2600..=0x27BF  // Misc Symbols & Dingbats
        | 0x2934..=0x2935
        | 0x2B05..=0x2B55
        | 0x3030
        | 0x303D
        | 0x3297
        | 0x3299
        | 0x1F000..=0x1FAFF // Mahjong / Pictographs / Emoticons / Supplemental Symbols
    )
}

pub fn strip_emojis(raw: &str) -> String {
    raw.chars().filter(|&ch| !is_emoji_char(ch)).collect()
}

pub fn sanitize_for_tts(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '*' | '`' | '#' | '>' | '_') || is_emoji_char(ch) {
            continue;
        }
        out.push(ch);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentence_splitter_flushes_on_punctuation_and_strips_markdown() {
        let mut sp = SentenceSplitter::new();
        assert!(sp.push_delta("卧槽").is_empty());
        let s1 = sp.push_delta("，这波**翻滚**帅呆了！😂🔥下面继续");
        assert_eq!(s1, vec!["卧槽，这波翻滚帅呆了！"]);
        let tail = sp.finish();
        assert_eq!(tail.as_deref(), Some("下面继续"));
        assert_eq!(strip_emojis("哎哟，这波稳了！🎮✨"), "哎哟，这波稳了！");
    }
}
