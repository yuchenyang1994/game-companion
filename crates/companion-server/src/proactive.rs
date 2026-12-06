use std::time::{Duration, Instant};

use companion_protocol::Chattiness;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct ProactiveDecision {
    #[serde(default)]
    pub scene: String,
    #[serde(default)]
    pub should_speak: bool,
    #[serde(default)]
    pub event_note: String,
    #[serde(default)]
    pub utterance: Option<String>,
}

/// 服务端主动发言门控状态：负责冷落退避（Ignored Backoff）与静默观察缓冲
pub struct ProactiveGateState {
    consecutive_ignored: u32,
    last_proactive_at: Option<Instant>,
    silent_notes: Vec<String>,
}

impl Default for ProactiveGateState {
    fn default() -> Self {
        Self {
            consecutive_ignored: 0,
            last_proactive_at: None,
            silent_notes: Vec::new(),
        }
    }
}

impl ProactiveGateState {
    pub fn effective_cooldown(&self, chattiness: Chattiness) -> Duration {
        let base_secs = match chattiness {
            Chattiness::Quiet => 120u64,
            Chattiness::Normal => 45u64,
            Chattiness::Chatty => 20u64,
        };
        let shift = self.consecutive_ignored.min(3);
        let scaled = base_secs.saturating_mul(1u64 << shift).min(300);
        Duration::from_secs(scaled)
    }

    pub fn can_fire(&self, now: Instant, chattiness: Chattiness, muted: bool) -> bool {
        if muted {
            return false;
        }
        let cooldown = self.effective_cooldown(chattiness);
        match self.last_proactive_at {
            Some(last) => now.saturating_duration_since(last) >= cooldown,
            None => true,
        }
    }

    /// 玩家主动发话或回复 -> 立即重置冷落退避
    pub fn record_user_interaction(&mut self) {
        self.consecutive_ignored = 0;
    }

    /// AI 成功主动说出一句话 -> 记录时间并递增未回应计数（直到玩家搭理才清零）
    pub fn record_proactive_spoke(&mut self, now: Instant) {
        self.last_proactive_at = Some(now);
        self.consecutive_ignored = self.consecutive_ignored.saturating_add(1);
    }

    /// 静默观察记入内存缓冲；攒够 6 条自动打包返回，交由上层写入一条紧凑 L1 摘要
    pub fn record_silent_note(&mut self, note: &str) -> Option<String> {
        let trimmed = note.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.silent_notes.push(trimmed.to_string());
        if self.silent_notes.len() >= 6 {
            let merged = self.silent_notes.join(" → ");
            self.silent_notes.clear();
            return Some(merged);
        }
        None
    }

    pub fn recent_silent_notes(&self) -> &[String] {
        &self.silent_notes
    }
}

/// 解析快脑返回的结构化 Silence-First 决策，并施加代码层硬拦截：
/// - 只要 scene 为 combat / cutscene，强制静音（绝不战中吵人或抢剧情台词）
/// - 容忍 Markdown ```json 代码块包裹
pub fn parse_proactive_decision(raw: &str) -> ProactiveDecision {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("[SILENT]") {
        return ProactiveDecision {
            scene: "exploration".to_string(),
            should_speak: false,
            event_note: rest.trim().to_string(),
            utterance: None,
        };
    }

    let json_slice = extract_json_object(trimmed).unwrap_or(trimmed);
    let mut decision: ProactiveDecision = serde_json::from_str(json_slice).unwrap_or_else(|_| {
        // 降级兜底：若小模型未按 JSON 格式返回，默认按静默记录处理以免误打扰
        ProactiveDecision {
            scene: "unknown".to_string(),
            should_speak: false,
            event_note: trimmed.chars().take(60).collect(),
            utterance: None,
        }
    });

    // 硬红线：激战与过场播片一律强制静音
    let scene_lower = decision.scene.trim().to_ascii_lowercase();
    if matches!(scene_lower.as_str(), "combat" | "cutscene") {
        decision.should_speak = false;
        decision.utterance = None;
    }

    if decision
        .utterance
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none()
    {
        decision.should_speak = false;
        decision.utterance = None;
    }

    decision
}

fn extract_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    if end > start {
        Some(&s[start..=end])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_guard_mutes_combat_and_cutscene_even_if_model_wants_to_speak() {
        let raw = r#"```json
        {"scene":"cutscene","should_speak":true,"event_note":"梅琳娜正在说话","utterance":"哇她在说重要台词！"}
        ```"#;
        let d = parse_proactive_decision(raw);
        assert!(!d.should_speak);
        assert!(d.utterance.is_none());
        assert_eq!(d.event_note, "梅琳娜正在说话");

        let ok_raw = r#"{"scene":"death","should_speak":true,"event_note":"被大树守卫一戟秒了","utterance":"好家伙，满血直接蒸发啊！"}"#;
        let d2 = parse_proactive_decision(ok_raw);
        assert!(d2.should_speak);
        assert_eq!(d2.utterance.as_deref(), Some("好家伙，满血直接蒸发啊！"));
    }

    #[test]
    fn ignored_backoff_doubles_cooldown_and_resets_on_user_reply() {
        let mut gate = ProactiveGateState::default();
        let t0 = Instant::now();

        assert_eq!(gate.effective_cooldown(Chattiness::Normal), Duration::from_secs(45));
        assert!(gate.can_fire(t0, Chattiness::Normal, false));

        gate.record_proactive_spoke(t0);
        // 1 次未回应 -> 90s
        assert_eq!(gate.effective_cooldown(Chattiness::Normal), Duration::from_secs(90));
        assert!(!gate.can_fire(t0 + Duration::from_secs(60), Chattiness::Normal, false));
        assert!(gate.can_fire(t0 + Duration::from_secs(95), Chattiness::Normal, false));

        gate.record_proactive_spoke(t0 + Duration::from_secs(95));
        // 2 次未回应 -> 180s
        assert_eq!(gate.effective_cooldown(Chattiness::Normal), Duration::from_secs(180));

        // 玩家搭理 -> 立即重置回 45s
        gate.record_user_interaction();
        assert_eq!(gate.effective_cooldown(Chattiness::Normal), Duration::from_secs(45));
    }
}
