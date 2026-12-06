use companion_llm::{ContentPart, Message};
use companion_protocol::{DEFAULT_GAME_ID, GLOBAL_GAME_ID, ProvidersConfig};

use crate::SqliteStore;

#[test]
fn settings_and_api_key_persist_across_reopen() {
    let dir = std::env::temp_dir().join(format!("gc-store-test-{}", uuid::Uuid::new_v4()));
    let db_path = dir.join("companion.db");

    {
        let store = SqliteStore::open(&db_path).unwrap();
        let mut providers = ProvidersConfig::default();
        providers.vlm.model = "deepseek::deepseek-chat".to_string();
        providers.vlm.api_key = Some("sk-test-secret-987654321".to_string());
        store.set_setting_json("providers", &providers).unwrap();
    }

    // 重新打开同一数据库验证幂等迁移与数据完整读回
    let reopened = SqliteStore::open(&db_path).unwrap();
    let loaded: ProvidersConfig = reopened
        .get_setting_json("providers")
        .unwrap()
        .expect("providers setting should persist");
    assert_eq!(loaded.vlm.model, "deepseek::deepseek-chat");
    assert_eq!(
        loaded.vlm.api_key.as_deref(),
        Some("sk-test-secret-987654321")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn games_are_keyed_by_id_and_ai_can_fill_display_name() {
    let store = SqliteStore::open_in_memory().unwrap();

    let created = store.upsert_game("zelda-totk", None, Some("大师模式".into())).unwrap();
    assert_eq!(created.id, "zelda-totk");
    assert_eq!(created.display_name, None);
    assert_eq!(created.effective_name(), "zelda-totk");

    // 模拟 AI 看完画面后自动补充展示名
    let named = store
        .set_game_display_name("zelda-totk", Some("塞尔达传说：王国之泪".into()))
        .unwrap();
    assert_eq!(named.id, "zelda-totk");
    assert_eq!(named.effective_name(), "塞尔达传说：王国之泪");
    assert_eq!(named.notes, "大师模式");

    let list = store.list_games().unwrap();
    assert!(list.iter().any(|g| g.id == "zelda-totk"));
    assert!(list.iter().any(|g| g.id == DEFAULT_GAME_ID));
    assert!(!list.iter().any(|g| g.id == GLOBAL_GAME_ID));
}

#[test]
fn messages_strip_image_base64_and_separate_compacted_history() {
    let store = SqliteStore::open_in_memory().unwrap();
    let session = store.get_or_create_active_session(DEFAULT_GAME_ID).unwrap();

    let img_msg = Message::user_parts(vec![
        ContentPart::Text {
            text: "看看这把武器强不强".to_string(),
        },
        ContentPart::Image {
            mime_type: "image/jpeg".to_string(),
            data_b64: "SUPER_HUGE_BASE64_PAYLOAD_1234567890".to_string(),
            label: Some("装备栏".to_string()),
        },
    ]);
    store.append_message(&session.id, None, &img_msg, None).unwrap();
    store
        .append_message(&session.id, None, &Message::assistant_text("前期开荒很强！"), None)
        .unwrap();
    store
        .append_message(&session.id, None, &Message::user_text("下一关怎么走？"), None)
        .unwrap();

    // 校验入库后原始 Base64 已被剥离
    let active = store.load_active_llm_messages(&session.id).unwrap();
    assert_eq!(active.len(), 3);
    assert!(!active[0].has_images());
    assert!(active[0].joined_text().contains("装备栏"));
    assert!(!active[0].joined_text().contains("SUPER_HUGE_BASE64"));

    // 标记前 2 条已压缩：LLM 恢复窗口只载入第 3 条，但 UI 历史仍能看到全部 3 条
    let marked = store
        .mark_oldest_active_messages_compacted(&session.id, 2)
        .unwrap();
    assert_eq!(marked, 2);

    let active_after = store.load_active_llm_messages(&session.id).unwrap();
    assert_eq!(active_after.len(), 1);
    assert_eq!(active_after[0].joined_text(), "下一关怎么走？");

    let ui_history = store.load_recent_ui_messages(&session.id, 20).unwrap();
    assert_eq!(ui_history.len(), 3);
}

#[test]
fn hierarchical_summaries_isolate_per_game_and_roll_up_l1_to_l2() {
    let store = SqliteStore::open_in_memory().unwrap();
    store.upsert_game("elden-ring", Some("艾尔登法环".into()), None).unwrap();
    store.upsert_game("hollow-knight", Some("空洞骑士".into()), None).unwrap();

    store
        .append_summary(None, GLOBAL_GAME_ID, None, 2, "玩家讨厌剧透，喜欢简短吐槽", 1)
        .unwrap();
    let s1 = store
        .append_summary(None, "elden-ring", None, 1, "卡在恶兆三次", 4)
        .unwrap();
    let s2 = store
        .append_summary(None, "elden-ring", None, 1, "换大剑击败恶兆进史东薇尔城", 4)
        .unwrap();
    let _s3 = store
        .append_summary(None, "elden-ring", None, 1, "正在探索城墙屋顶", 2)
        .unwrap();
    store
        .append_summary(None, "hollow-knight", None, 1, "刚拿到螳螂爪", 3)
        .unwrap();

    // L1 -> L2 向上合并 s1 + s2
    store
        .replace_with_rollup_l2("elden-ring", "已用大剑流击败恶兆，进入史东薇尔城。", &[s1.id, s2.id])
        .unwrap();

    let er_active = store.load_active_summaries("elden-ring").unwrap();
    assert!(er_active.global_summary.unwrap().contains("讨厌剧透"));
    assert!(er_active.game_overview.unwrap().contains("史东薇尔城"));
    assert_eq!(er_active.recent_l1.len(), 1);
    assert!(er_active.recent_l1[0].content.contains("屋顶"));

    // 空洞骑士的记忆必须完全隔离，且纯 SQL 历史检索不串台
    let hk_active = store.load_active_summaries("hollow-knight").unwrap();
    assert!(hk_active.game_overview.is_none());
    assert_eq!(hk_active.recent_l1.len(), 1);

    let er_logs = store.search_history_logs("elden-ring", Some("恶兆"), 10).unwrap();
    assert!(!er_logs.is_empty());
    assert!(er_logs.iter().all(|item| !item.content.contains("螳螂爪")));
}
