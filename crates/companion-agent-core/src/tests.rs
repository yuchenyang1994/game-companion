use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use companion_llm::{ContentPart, Message, MockLlmClient, MockTurn, Role};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::{
    AgentConfig, AgentEvent, AgentSession, AgentTool, CompactionConfig, ToolContext, ToolOutput,
    ToolRegistry,
};

struct EchoGuideTool;

#[async_trait]
impl AgentTool for EchoGuideTool {
    fn name(&self) -> &str {
        "lookup_guide"
    }

    fn description(&self) -> &str {
        "查询游戏 Boss 攻略"
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": { "boss": { "type": "string" } },
            "required": ["boss"]
        })
    }

    async fn execute(&self, args: Value, _ctx: &ToolContext) -> Result<ToolOutput> {
        let boss = args
            .get("boss")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        Ok(ToolOutput::ok_with_summary(
            format!("{boss} 弱火与出血，二阶段起手注意翻滚躲开水鸟乱舞。"),
            format!("已查到 {boss} 攻略"),
        ))
    }
}

struct SlowTool {
    delay: Duration,
    steer_on_start: Option<(mpsc::UnboundedSender<String>, String)>,
}

#[async_trait]
impl AgentTool for SlowTool {
    fn name(&self) -> &str {
        "slow_search"
    }

    fn description(&self) -> &str {
        "模拟耗时联网搜索"
    }

    fn parameters_schema(&self) -> Value {
        json!({ "type": "object", "properties": {} })
    }

    async fn execute(&self, _args: Value, _ctx: &ToolContext) -> Result<ToolOutput> {
        if let Some((tx, msg)) = &self.steer_on_start {
            let _ = tx.send(msg.clone());
        }
        tokio::time::sleep(self.delay).await;
        Ok(ToolOutput::ok("搜索结果：需要先把机关拉杆拉到右侧。"))
    }
}

#[tokio::test]
async fn streaming_text_turn_emits_deltas_and_records_history() {
    let mock = Arc::new(MockLlmClient::new(vec![MockTurn::text(vec![
        "卧槽，",
        "这招躲得漂亮！",
    ])]));
    let mut session = AgentSession::new(AgentConfig::default(), mock, ToolRegistry::new());
    let (tx, mut rx) = mpsc::channel(32);

    let outcome = session
        .run_turn(
            Message::user_text("刚才那波翻滚帅不帅？"),
            None,
            CancellationToken::new(),
            &tx,
        )
        .await
        .unwrap();

    assert!(!outcome.cancelled);
    assert_eq!(outcome.final_text, "卧槽，这招躲得漂亮！");
    assert_eq!(session.messages.len(), 2);

    let mut deltas = Vec::new();
    while let Ok(evt) = rx.try_recv() {
        if let AgentEvent::TextDelta { delta, .. } = evt {
            deltas.push(delta);
        }
    }
    assert_eq!(deltas, vec!["卧槽，", "这招躲得漂亮！"]);
}

#[tokio::test]
async fn multi_step_tool_call_loop_executes_and_completes() {
    let mock = Arc::new(MockLlmClient::new(vec![
        MockTurn::tool_call("call_1", "lookup_guide", json!({ "boss": "玛莲妮亚" })),
        MockTurn::text(vec!["她弱火和出血，二阶段起手记得先拉开距离躲水鸟！"]),
    ]));

    let mut tools = ToolRegistry::new();
    tools.register(EchoGuideTool);
    let mut session = AgentSession::new(AgentConfig::default(), mock.clone(), tools);
    let (tx, mut rx) = mpsc::channel(32);

    let outcome = session
        .run_turn(
            Message::user_text("女武神弱什么？"),
            None,
            CancellationToken::new(),
            &tx,
        )
        .await
        .unwrap();

    assert_eq!(outcome.steps, 2);
    assert!(outcome.final_text.contains("弱火和出血"));
    // 历史：User -> Assistant(ToolCall) -> Tool(ToolResult) -> Assistant(Text)
    assert_eq!(session.messages.len(), 4);

    let mut saw_tool_start = false;
    let mut saw_tool_finish = false;
    while let Ok(evt) = rx.try_recv() {
        match evt {
            AgentEvent::ToolCallStarted { name, .. } if name == "lookup_guide" => {
                saw_tool_start = true;
            }
            AgentEvent::ToolCallFinished { name, is_error, .. }
                if name == "lookup_guide" && !is_error =>
            {
                saw_tool_finish = true;
            }
            _ => {}
        }
    }
    assert!(saw_tool_start && saw_tool_finish);
}

#[tokio::test]
async fn barge_in_cancellation_aborts_tool_cleanly_without_orphaned_tool_calls() {
    let mock = Arc::new(MockLlmClient::new(vec![MockTurn::tool_call(
        "call_slow",
        "slow_search",
        json!({}),
    )]));

    let mut tools = ToolRegistry::new();
    tools.register(SlowTool {
        delay: Duration::from_secs(5),
        steer_on_start: None,
    });

    let mut session = AgentSession::new(AgentConfig::default(), mock, tools);
    let cancel = CancellationToken::new();
    let cancel_trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(40)).await;
        cancel_trigger.cancel();
    });

    let (tx, _rx) = mpsc::channel(32);
    let outcome = session
        .run_turn(Message::user_text("帮我搜下这个解谜"), None, cancel, &tx)
        .await
        .unwrap();

    assert!(outcome.cancelled);
    // 关键不变式：被中途打断时绝不能留下悬空的 Assistant(ToolCall)
    assert!(
        !session.messages.iter().any(|m| m.has_tool_calls()),
        "cancelled tool call must not corrupt message history"
    );
}

#[tokio::test]
async fn steering_injects_mid_flight_guidance_before_next_llm_step() {
    let mock = Arc::new(MockLlmClient::new(vec![
        MockTurn::tool_call("call_s1", "slow_search", json!({})),
        MockTurn::text(vec!["好的，那我直接说最简解法：把拉杆推到右边就行。"]),
    ]));

    let mut session = AgentSession::new(AgentConfig::default(), mock.clone(), ToolRegistry::new());
    let steer_tx = session.steering_handle();
    session.tools.register(SlowTool {
        delay: Duration::from_millis(20),
        steer_on_start: Some((steer_tx, "说简单点，别剧透剧情".to_string())),
    });

    let (tx, _rx) = mpsc::channel(32);
    let outcome = session
        .run_turn(
            Message::user_text("这机关怎么过？"),
            None,
            CancellationToken::new(),
            &tx,
        )
        .await
        .unwrap();

    assert!(!outcome.cancelled);
    let reqs = mock.recorded_requests();
    assert_eq!(reqs.len(), 2);
    // 第二次请求必须已经携带中途插话内容
    let second_req_has_steering = reqs[1]
        .messages
        .iter()
        .any(|m| m.role == Role::User && m.joined_text().contains("说简单点，别剧透剧情"));
    assert!(second_req_has_steering);
}

#[tokio::test]
async fn three_tier_compaction_prunes_old_images_and_compacts_long_history() {
    let mock = Arc::new(MockLlmClient::new(vec![
        // Turn 1
        MockTurn::text(vec!["第一回合回复"]),
        // Turn 2
        MockTurn::text(vec!["第二回合回复"]),
        // Turn 3 -> 触发 L3 摘要压缩先消耗 1 次 LLM 调用，再执行正常回答
        MockTurn::text(vec!["摘要：玩家在史东薇尔城探索并连续击败两名骑士。"]),
        MockTurn::text(vec!["第三回合结合最新画面回复"]),
    ]));

    let mut cfg = AgentConfig::default();
    cfg.compaction = CompactionConfig {
        keep_recent_image_turns: 1,
        max_messages_before_compact: 4,
        keep_recent_messages_after_compact: 2,
        ..CompactionConfig::default()
    };

    let mut session = AgentSession::new(cfg, mock.clone(), ToolRegistry::new());
    let (tx, mut rx) = mpsc::channel(32);

    for idx in 1..=3 {
        let user_msg = Message::user_parts(vec![
            ContentPart::Text {
                text: format!("第 {idx} 次看屏"),
            },
            ContentPart::Image {
                mime_type: "image/jpeg".to_string(),
                data_b64: format!("FAKE_B64_FRAME_{idx}"),
                label: Some(format!("T=0 帧#{idx}")),
            },
        ]);
        session
            .run_turn(user_msg, None, CancellationToken::new(), &tx)
            .await
            .unwrap();
    }

    let reqs = mock.recorded_requests();
    // 验证 L1：第 2 轮发送给 LLM 时，第 1 轮的图片必须已被剥离，只剩当前第 2 轮图片
    let req2_image_count: usize = reqs[1]
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .filter(|p| matches!(p, ContentPart::Image { .. }))
        .count();
    assert_eq!(req2_image_count, 1, "only latest turn image should be sent");

    // 验证 L3：第 3 轮触发自动压缩，记忆流写入摘要且发出 ContextCompacted 事件
    assert!(!session.memories.episodic().is_empty());
    assert!(
        session.memories.episodic()[0]
            .summary
            .contains("史东薇尔城")
    );

    let mut saw_compacted = false;
    while let Ok(evt) = rx.try_recv() {
        if let AgentEvent::ContextCompacted {
            removed_messages, ..
        } = evt
        {
            assert!(removed_messages > 0);
            saw_compacted = true;
        }
    }
    assert!(saw_compacted);
}

#[tokio::test]
async fn l1_summaries_roll_up_into_l2_game_overview() {
    let mock = Arc::new(MockLlmClient::new(vec![
        // L1 -> L2 rollup summary response
        MockTurn::text(vec!["已击败恶兆与葛瑞克，当前使用大剑流探索利耶尼亚湖区。"]),
        // Normal turn response
        MockTurn::text(vec!["湖区魔法学院门口注意躲魔法弹！"]),
    ]));

    let mut cfg = AgentConfig::default();
    cfg.compaction.max_l1_summaries_before_rollup = 2;
    cfg.compaction.keep_recent_l1_after_rollup = 1;

    let mut session = AgentSession::new(cfg, mock, ToolRegistry::new());
    session.memories.push_episodic("第一次见恶兆暴毙两次", true);
    session.memories.push_episodic("击败恶兆进入史东薇尔城", true);
    session.memories.push_episodic("击败葛瑞克抵达利耶尼亚", true);

    let (tx, mut rx) = mpsc::channel(32);
    let outcome = session
        .run_turn(
            Message::user_text("前面就是魔法学院了吗？"),
            None,
            CancellationToken::new(),
            &tx,
        )
        .await
        .unwrap();

    assert!(!outcome.cancelled);
    assert_eq!(session.memories.episodic().len(), 1);
    assert!(
        session
            .memories
            .game_overview()
            .unwrap_or("")
            .contains("利耶尼亚")
    );

    let mut saw_rollup = false;
    while let Ok(evt) = rx.try_recv() {
        if let AgentEvent::SummariesRolledUp {
            consumed_l1_ids,
            new_overview,
        } = evt
        {
            assert_eq!(consumed_l1_ids.len(), 2);
            assert!(new_overview.contains("利耶尼亚"));
            saw_rollup = true;
        }
    }
    assert!(saw_rollup);
}

struct CropStubTool;

#[async_trait]
impl AgentTool for CropStubTool {
    fn name(&self) -> &str {
        "inspect_screen_region"
    }
    fn description(&self) -> &str {
        "局部高清裁剪"
    }
    fn parameters_schema(&self) -> Value {
        json!({ "type": "object", "properties": {} })
    }
    async fn execute(&self, _args: Value, _ctx: &ToolContext) -> Result<ToolOutput> {
        Ok(ToolOutput::ok_with_image(
            "已截取右下角小地图高清图",
            "裁剪右下角",
            "image/jpeg",
            "CROP_JPEG_B64",
            Some("bottom_right".to_string()),
        ))
    }
}

#[tokio::test]
async fn tool_attached_image_is_injected_into_next_vlm_step() {
    let mock = Arc::new(MockLlmClient::new(vec![
        MockTurn::tool_call("call_crop", "inspect_screen_region", json!({})),
        MockTurn::text(vec!["小地图右下角有个隐藏传送点！"]),
    ]));
    let mut tools = ToolRegistry::new();
    tools.register(CropStubTool);

    let mut session = AgentSession::new(AgentConfig::default(), mock.clone(), tools);
    let (tx, _rx) = mpsc::channel(32);
    let outcome = session
        .run_turn(
            Message::user_text("右下角小地图那个红点是啥？"),
            None,
            CancellationToken::new(),
            &tx,
        )
        .await
        .unwrap();

    assert!(outcome.final_text.contains("传送点"));
    let reqs = mock.recorded_requests();
    assert_eq!(reqs.len(), 2);
    let has_crop_img = reqs[1]
        .messages
        .iter()
        .flat_map(|m| m.parts.iter())
        .any(|p| matches!(p, ContentPart::Image { data_b64, .. } if data_b64 == "CROP_JPEG_B64"));
    assert!(has_crop_img, "next VLM step should receive tool-attached crop image");
}
