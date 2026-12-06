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

pub fn sanitize_for_tts(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '*' | '`' | '#' | '>' | '_') {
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
        let s1 = sp.push_delta("，这波**翻滚**帅呆了！下面继续");
        assert_eq!(s1, vec!["卧槽，这波翻滚帅呆了！"]);
        let tail = sp.finish();
        assert_eq!(tail.as_deref(), Some("下面继续"));
    }
}
