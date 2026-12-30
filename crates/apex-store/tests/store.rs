use apex_store::*;
fn sample(id: &str, map: &str) -> Review {
    Review {
        game: Match {
            id: id.into(),
            capture: "live".into(),
            map_name: map.into(),
            legend: "Ash".into(),
            mode: "ranked".into(),
            status: "complete".into(),
            ..Default::default()
        },
        stats: Some(Stats {
            kills: Some(3),
            rp_delta: Some(-5),
            rank_tier: Some("钻石 III".into()),
            rank_points: Some(13110),
            ..Default::default()
        }),
        combat_events: ["combat", "death", "drop"]
            .map(|kind| CombatEvent {
                id: kind.into(),
                kind: kind.into(),
                map_x: Some(101.),
                map_y: Some(102.),
                confidence: 0.9,
                counted: true,
                ..Default::default()
            })
            .into(),
        track_points: vec![TrackPoint {
            timestamp_ms: 20,
            map_x: 103.,
            map_y: 104.,
            confidence: 0.9,
            ..Default::default()
        }],
        ring_zones: vec![RingZone {
            round: 1,
            radius: 20.,
            kind: "next".into(),
            source: "minimap_arc".into(),
            closing_started_at_ms: Some(30),
            closed_at_ms: Some(40),
            ..Default::default()
        }],
        squad_members: Vec::new(),
    }
}
fn details(review: &Review) -> MatchDetails {
    let stats = review.stats.clone().unwrap_or_default();
    MatchDetails {
        map_name: review.game.map_name.clone(),
        legend: review.game.legend.clone(),
        placement: stats.placement,
        kills: stats.kills,
        assists: stats.assists,
        knocks: stats.knocks,
        damage: stats.damage,
        rank_tier: stats.rank_tier,
        rank_points: stats.rank_points,
        rp_delta: stats.rp_delta,
        account_name: review.game.account_name.clone(),
    }
}

#[test]
fn reopen_replace_rollback_delete() -> rusqlite::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let mut a = sample("1", "Olympus");
    Store::open(&path)?.save(&a)?;
    let mut db = Store::open(&path)?;
    let loaded = db.review("1")?.unwrap();
    assert_eq!(loaded, a);
    assert_eq!(serde_json::to_value(&loaded).unwrap()["stats"]["kills"], 3);
    let mut bad = a.clone();
    bad.game.legend = "Pathfinder".into();
    bad.ring_zones[0].confidence = 1.1;
    assert!(db.save(&bad).is_err());
    assert_eq!(db.review("1")?, Some(a.clone()));
    a.stats = None;
    a.game.started_at = 4;
    a.track_points.clear();
    a.combat_events.pop();
    db.save(&a)?;
    assert_eq!(db.review("1")?, Some(a));
    assert!(db.delete("1")?);
    assert!(!db.delete("1")?);
    assert!(db.review("1")?.is_none());
    db.save(&sample("1", "Olympus"))?;
    Ok(())
}
#[test]
fn delete_match_cascades_revokes_sync_and_optionally_removes_media()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let database = dir.path().join("review.sqlite");
    let mut db = Store::open(&database)?;
    db.upsert_hwapex_binding(&hwapex_binding("A"))?;
    let video = dir.path().join("match.mp4");
    let snapshot = dir.path().join("match.jpg");
    let bookmarks = video.with_extension("bookmarks.json");
    for path in [&video, &snapshot, &bookmarks] {
        std::fs::write(path, b"temporary")?;
    }
    let mut review = sample("delete-me", "Olympus");
    review.game.account_name = "A".into();
    review.game.video_path = Some(video.to_string_lossy().into_owned());
    review.game.review_snapshot_path = Some(snapshot.to_string_lossy().into_owned());
    review.squad_members = vec![SquadMember {
        player_name: "Teammate".into(),
        ..Default::default()
    }];
    db.save(&review)?;
    assert!(
        db.next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
            .is_some()
    );

    assert!(db.delete_match("delete-me", false)?);
    assert!(video.exists() && snapshot.exists() && bookmarks.exists());
    assert!(db.review("delete-me")?.is_none());
    assert!(db.stats("delete-me")?.is_none());
    assert!(db.heatmap("Olympus")?.is_empty());
    assert_eq!(
        db.hwapex_outbox_summary("http://localhost:18080", "7")?
            .pending_count,
        0
    );

    db.save(&review)?;
    assert!(db.delete_match("delete-me", true)?);
    assert!(!video.exists() && !snapshot.exists() && !bookmarks.exists());
    assert!(db.review("delete-me")?.is_none());
    assert_eq!(
        rusqlite::Connection::open(&database)?.query_row(
            "SELECT COUNT(*) FROM match_squad_members WHERE match_id='delete-me'",
            [],
            |row| row.get::<_, i64>(0),
        )?,
        0
    );
    assert!(!db.delete_match("delete-me", true)?);

    db.save(&review)?;
    assert!(db.delete_match("delete-me", true)?);
    Ok(())
}

#[test]
fn delete_match_rejects_unsafe_media_paths_before_deleting_the_row()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("not-video.txt");
    std::fs::write(&file, b"keep")?;
    let mut db = Store::open(":memory:")?;
    let mut review = sample("unsafe", "Olympus");
    review.game.video_path = Some(file.to_string_lossy().into_owned());
    db.save(&review)?;
    assert!(db.delete_match("unsafe", true).is_err());
    assert!(db.review("unsafe")?.is_some());
    assert!(file.exists());
    assert!(db.delete_match("unsafe", false)?);
    assert!(file.exists());
    Ok(())
}

#[test]
fn ranked_stats_arrive_after_summary_save() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("summary-first", "Storm Point");
    review.stats = Some(Stats {
        kills: Some(2),
        assists: Some(1),
        damage: Some(664),
        ..Default::default()
    });
    db.save(&review)?;
    assert!(db.update_match_ranked_stats(
        "summary-first",
        Some("钻石 III"),
        Some(13110),
        Some(128),
    )?);
    assert_eq!(
        db.stats("summary-first")?,
        Some(Stats {
            kills: Some(2),
            assists: Some(1),
            damage: Some(664),
            rank_tier: Some("钻石 III".into()),
            rank_points: Some(13110),
            rp_delta: Some(128),
            ..Default::default()
        })
    );
    assert!(db.update_match_ranked_stats_with_source_for_account(
        "summary-first",
        None,
        None,
        Some(-16),
        None,
        "verified_ranked_page",
        false,
    )?);
    assert_eq!(db.stats("summary-first")?.unwrap().rank_points, Some(13110));
    assert!(!db.update_match_ranked_stats_with_source_for_account(
        "summary-first",
        None,
        None,
        Some(-16),
        None,
        "verified_ranked_page",
        false,
    )?);
    assert_eq!(db.review("summary-first")?.unwrap().game.mode, "Ranked");
    assert!(!db.update_match_ranked_stats("missing", Some("黄金"), Some(654), Some(-33))?);
    Ok(())
}

#[test]
fn implausible_combat_stats_are_discarded_on_write_and_read() -> rusqlite::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let mut db = Store::open(&path)?;
    let mut review = sample("1", "Olympus");
    let stats = review.stats.as_mut().unwrap();
    stats.assists = Some(1201501650);
    stats.participations = Some(-1);
    stats.damage = Some(30001);
    db.save(&review)?;
    let stats = db.stats("1")?.unwrap();
    assert_eq!(stats.kills, Some(3));
    assert_eq!(stats.assists, None);
    assert_eq!(stats.participations, None);
    assert_eq!(stats.damage, None);

    rusqlite::Connection::open(&path)?.execute(
        "UPDATE match_stats SET assists=1201501650 WHERE match_id='1'",
        [],
    )?;
    assert_eq!(Store::open(&path)?.stats("1")?.unwrap().assists, None);
    Ok(())
}

#[test]
fn filters_and_counts() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut a = sample("a", "Olympus");
    db.save(&a)?;
    a.game.id = "b".into();
    a.game.legend = "Loba".into();
    a.game.started_at = 5;
    a.combat_events[0].counted = false;
    a.combat_events[1].map_x = None;
    a.combat_events[1].map_y = None;
    db.save(&a)?;
    db.save(&sample("c", "Storm Point"))?;
    assert_eq!(db.list(Filter::default())?[0], a.game);
    let mut f = Filter {
        map_name: Some("Olympus"),
        legend: Some("Ash"),
        mode: Some("ranked"),
    };
    assert_eq!(db.list(f)?.len(), 1);
    f.mode = Some("pubs");
    assert!(db.list(f)?.is_empty());
    let points = db.heatmap("Olympus")?;
    assert_eq!(
        points
            .iter()
            .map(|p| (p.kind.as_str(), p.count))
            .collect::<Vec<_>>(),
        [("combat", 1), ("death", 1), ("drop", 2)]
    );
    Ok(())
}

#[test]
fn lightweight_list_summaries_agree_with_full_match_details() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("summary", "Olympus");
    review.game.mode = "排位".into();
    review.game.rp_source = "ranked_top_unverified".into();
    review.game.needs_review = true;
    review.game.review_note = Some("排位分待核对".into());
    review.squad_members = (0..3)
        .map(|slot| apex_store::SquadMember {
            player_name: format!("player-{slot}"),
            is_local: slot == 1,
            damage: Some(100 + slot),
            ..Default::default()
        })
        .collect();
    review.combat_events.push(CombatEvent {
        id: "uncounted-death".into(),
        timestamp_ms: 30,
        kind: "death".into(),
        counted: false,
        ..Default::default()
    });
    db.save(&review)?;
    let rows = db.list_summaries_for_account(Filter::default(), None)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].deaths, 1);
    assert_eq!(rows[0].squad_members, review.squad_members);
    assert_eq!(rows[0].game.mode, "ranked");
    assert_eq!(rows[0].game.rp_source, "ranked_top_unverified");
    assert!(rows[0].game.needs_review);
    assert_eq!(rows[0].game.review_note, review.game.review_note);
    let detail = db.review("summary")?.unwrap();
    assert_eq!(rows[0].game, detail.game);
    assert_eq!(rows[0].stats, detail.stats);
    assert_eq!(detail.track_points, review.track_points);
    assert_eq!(detail.ring_zones, review.ring_zones);
    Ok(())
}

#[test]
fn heatmap_excludes_low_confidence_and_extreme_edge_points() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("noise", "Olympus");
    review.combat_events[0].confidence = 0.1;
    review.combat_events[1].map_x = Some(20.);
    review.track_points[0].confidence = 0.1;
    db.save(&review)?;
    let heat = db.heatmap("Olympus")?;
    assert_eq!(heat.len(), 1);
    assert_eq!(heat[0].kind, "drop");
    assert!(db.landing_spots_for_account("Olympus", None)?.is_empty());
    Ok(())
}

#[test]
fn upgrade_keeps_existing_stats() -> rusqlite::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let db = rusqlite::Connection::open(&path)?;
    db.execute_batch(include_str!("../src/001.sql"))?;
    db.execute_batch(
        "INSERT INTO matches(id,started_at,status,map_name,mode,legend) VALUES('old',123,'complete','map','ranked','Ash');
 INSERT INTO match_stats VALUES('old',3,4,2,1,1024,60,-5);",
    )?;
    drop(db);
    let db = Store::open(path)?;
    assert_eq!(
        db.stats("old")?,
        Some(Stats {
            placement: Some(3),
            kills: Some(4),
            assists: Some(2),
            participations: Some(1),
            damage: Some(1024),
            survival_secs: Some(60),
            rp_delta: Some(-5),
            ..Default::default()
        })
    );
    Ok(())
}

#[test]
fn upgrade_v2_rank_columns() -> rusqlite::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v2.sqlite");
    let db = rusqlite::Connection::open(&path)?;
    db.execute_batch(include_str!("../src/001.sql"))?;
    db.execute_batch(include_str!("../src/002.sql"))?;
    db.execute_batch("INSERT INTO matches(id,started_at,status,map_name,mode,legend) VALUES('old',0,'complete','map','ranked','Ash');
        INSERT INTO match_stats(match_id, kills) VALUES('old', 2);")?;
    drop(db);
    let mut db = Store::open(&path)?;
    let stats = db.stats("old")?.unwrap();
    assert_eq!(
        (stats.kills, stats.rank_tier, stats.rank_points),
        (Some(2), None, None)
    );
    let game = sample("ranked", "Olympus");
    db.save(&game)?;
    drop(db);
    assert_eq!(Store::open(&path)?.review("ranked")?, Some(game));
    Ok(())
}

#[test]
fn account_migration_is_safe_for_fresh_and_v3_databases() -> rusqlite::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let fresh = dir.path().join("fresh.sqlite");
    drop(Store::open(&fresh)?);
    let raw = rusqlite::Connection::open(&fresh)?;
    assert_eq!(
        raw.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?,
        13
    );
    assert_eq!(
        raw.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('matches') WHERE name='account_name'",
            [],
            |row| row.get::<_, i64>(0),
        )?,
        1
    );
    drop(raw);

    let upgraded = dir.path().join("upgraded.sqlite");
    let raw = rusqlite::Connection::open(&upgraded)?;
    raw.execute_batch(include_str!("../src/001.sql"))?;
    raw.execute_batch(include_str!("../src/002.sql"))?;
    raw.execute_batch(include_str!("../src/003.sql"))?;
    raw.execute_batch(
        "INSERT INTO matches(id,started_at,status,map_name,mode,legend)
         VALUES('legacy',123,'complete','Olympus','ranked','Ash');
         INSERT INTO match_stats(match_id,kills) VALUES('legacy',2);
         INSERT INTO combat_events(match_id,id,timestamp_ms,kind,confidence,counted)
         VALUES('legacy','elim',1,'elim',1,1);
         INSERT INTO track_points(match_id,timestamp_ms,map_x,map_y,confidence)
         VALUES('legacy',1,2,3,1);
         INSERT INTO ring_zones(match_id,round,timestamp_ms,center_x,center_y,radius,kind,confidence)
         VALUES('legacy',1,1,2,3,4,'next',1);",
    )?;
    drop(raw);
    let mut db = Store::open(&upgraded)?;
    let legacy = db.review("legacy")?.unwrap();
    assert_eq!(legacy.game.account_name, "");
    assert_eq!(legacy.combat_events.len(), 1);
    assert_eq!(legacy.track_points.len(), 1);
    assert_eq!(legacy.track_points[0].actor, "self");
    assert_eq!(legacy.track_points[0].segment_id, 0);
    assert_eq!(legacy.ring_zones.len(), 1);
    assert_eq!(legacy.ring_zones[0].source, "legacy");
    assert_eq!(legacy.ring_zones[0].closing_started_at_ms, None);
    assert_eq!(legacy.ring_zones[0].closed_at_ms, None);
    assert_eq!(db.list_accounts()?[0].account_name, "");
    drop(db);
    assert_eq!(Store::open(&upgraded)?.review("legacy")?, Some(legacy));
    Ok(())
}

#[test]
fn account_queries_are_isolated_and_include_legacy_matches() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    for (id, account, started_at) in [
        ("misaka-old", " MisakaMikoto008 ", 10),
        ("misaka-new", "MisakaMikoto008", 40),
        ("xgboost", "xgboost", 30),
        ("legacy", "", 20),
    ] {
        let mut review = sample(id, "Olympus");
        review.game.account_name = account.into();
        review.game.started_at = started_at;
        if id == "xgboost" {
            for event in &mut review.combat_events {
                event.map_x = Some(108.);
                event.map_y = Some(109.);
            }
        }
        if id == "misaka-new" {
            let stats = review.stats.as_mut().unwrap();
            stats.rank_tier = Some("钻石 I".into());
            stats.rank_points = Some(20000);
        }
        db.save(&review)?;
    }
    let ids = |account| {
        db.list_for_account(Filter::default(), account)
            .map(|rows| rows.into_iter().map(|m| m.id).collect::<Vec<_>>())
    };
    assert_eq!(ids(None)?.len(), 4);
    assert_eq!(ids(Some("MisakaMikoto008"))?, ["misaka-new", "misaka-old"]);
    assert_eq!(ids(Some("xgboost"))?, ["xgboost"]);
    assert_eq!(ids(Some(""))?, ["legacy"]);
    assert!(ids(Some("unknown"))?.is_empty());
    assert_eq!(
        db.review("misaka-old")?.unwrap().game.account_name,
        "MisakaMikoto008"
    );

    let accounts = db.list_accounts()?;
    assert_eq!(
        accounts
            .iter()
            .map(|a| (a.account_name.as_str(), a.match_count, a.latest_started_at))
            .collect::<Vec<_>>(),
        [("MisakaMikoto008", 2, 40), ("xgboost", 1, 30), ("", 1, 20),]
    );
    assert_eq!(accounts[0].latest_rank_tier.as_deref(), Some("大师"));
    assert_eq!(accounts[0].latest_rank_points, Some(20000));
    let heat = db.heatmap_for_account("Olympus", Some("xgboost"))?;
    assert_eq!(heat.len(), 3);
    assert!(
        heat.iter()
            .all(|p| p.map_x == 108. && p.map_y == 109. && p.count == 1)
    );
    assert!(
        db.heatmap_for_account("Olympus", Some(""))?
            .iter()
            .all(|p| p.map_x == 101. && p.map_y == 102.)
    );
    assert_eq!(db.heatmap("Olympus")?.len(), 6);
    Ok(())
}

#[test]
fn delete_account_removes_only_its_database_rows_and_keeps_videos() -> rusqlite::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let video = dir.path().join("xgboost.mp4");
    std::fs::write(&video, b"keep me").unwrap();
    let mut db = Store::open(&path)?;
    let mut keep = sample("misaka", "Olympus");
    keep.game.account_name = "MisakaMikoto008".into();
    db.save(&keep)?;
    let mut remove = sample("xgboost", "Olympus");
    remove.game.account_name = "xgboost".into();
    remove.game.video_path = Some(video.display().to_string());
    db.save(&remove)?;

    assert_eq!(db.delete_account(" xgboost ")?, 1);
    assert_eq!(db.delete_account("xgboost")?, 0);
    assert!(db.review("xgboost")?.is_none());
    assert_eq!(db.review("misaka")?, Some(keep));
    assert!(video.exists());
    drop(db);
    let raw = rusqlite::Connection::open(path)?;
    for table in ["combat_events", "track_points", "ring_zones", "match_stats"] {
        assert_eq!(
            raw.query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE match_id='xgboost'"),
                [],
                |row| row.get::<_, i64>(0),
            )?,
            0
        );
        assert_eq!(
            raw.query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE match_id='misaka'"),
                [],
                |row| row.get::<_, i64>(0),
            )?,
            if table == "combat_events" { 3 } else { 1 }
        );
    }
    Ok(())
}

fn unclassified_accounts_with_nullable_legacy_rows() -> rusqlite::Result<tempfile::TempDir> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let raw = rusqlite::Connection::open(&path)?;
    raw.execute_batch(include_str!("../src/001.sql"))?;
    raw.execute_batch(include_str!("../src/002.sql"))?;
    raw.execute_batch(include_str!("../src/003.sql"))?;
    raw.execute_batch(
        "ALTER TABLE matches ADD COLUMN account_name TEXT;
         PRAGMA user_version=4;",
    )?;
    drop(raw);
    let mut db = Store::open(&path)?;
    for (id, account) in [
        ("null", ""),
        ("empty", ""),
        ("whitespace", ""),
        ("named", "MisakaMikoto008"),
    ] {
        let mut review = sample(id, "Olympus");
        review.game.account_name = account.into();
        review.game.started_at = if id == "named" { 10 } else { 0 };
        db.save(&review)?;
    }
    drop(db);
    let raw = rusqlite::Connection::open(&path)?;
    raw.execute_batch(
        "UPDATE matches SET account_name=NULL WHERE id='null';
         UPDATE matches SET account_name='   ' WHERE id='whitespace';",
    )?;
    Ok(dir)
}

#[test]
fn delete_unclassified_account_handles_null_empty_whitespace_and_children() -> rusqlite::Result<()>
{
    let dir = unclassified_accounts_with_nullable_legacy_rows()?;
    let video = dir.path().join("unclassified.mp4");
    std::fs::write(&video, b"keep me").unwrap();
    let mut db = Store::open(dir.path().join("review.sqlite"))?;
    let mut null_review = sample("null", "Olympus");
    null_review.game.video_path = Some(video.display().to_string());
    db.save(&null_review)?;
    drop(db);
    let raw = rusqlite::Connection::open(dir.path().join("review.sqlite"))?;
    raw.execute("UPDATE matches SET account_name=NULL WHERE id='null'", [])?;
    drop(raw);
    let mut db = Store::open(dir.path().join("review.sqlite"))?;

    let accounts = db.list_accounts()?;
    assert_eq!(
        accounts
            .iter()
            .map(|a| (a.account_name.as_str(), a.match_count))
            .collect::<Vec<_>>(),
        [("MisakaMikoto008", 1), ("", 3)]
    );
    assert_eq!(
        db.list_for_account(Filter::default(), Some(""))?
            .into_iter()
            .map(|m| m.id)
            .collect::<Vec<_>>(),
        ["empty", "null", "whitespace"]
    );
    assert_eq!(db.review("null")?.unwrap().game.account_name, "");

    assert_eq!(db.delete_account("")?, 3);
    assert_eq!(db.list(Filter::default())?.len(), 1);
    assert_eq!(db.list_accounts()?[0].account_name, "MisakaMikoto008");
    assert!(video.exists());
    drop(db);
    let raw = rusqlite::Connection::open(dir.path().join("review.sqlite"))?;
    raw.pragma_update(None, "foreign_keys", true)?;
    for table in ["combat_events", "track_points", "ring_zones", "match_stats"] {
        assert_eq!(
            raw.query_row(
                &format!(
                    "SELECT COUNT(*) FROM {table} WHERE match_id IN ('null','empty','whitespace')"
                ),
                [],
                |row| row.get::<_, i64>(0),
            )?,
            0
        );
    }
    assert_eq!(
        raw.prepare("PRAGMA foreign_key_check")?
            .query_map([], |_| Ok(()))?
            .count(),
        0
    );
    Ok(())
}

#[test]
fn rename_unclassified_account_merges_null_empty_and_whitespace() -> rusqlite::Result<()> {
    let dir = unclassified_accounts_with_nullable_legacy_rows()?;
    let mut db = Store::open(dir.path().join("review.sqlite"))?;
    assert!(db.rename_account("", "  ").is_err());
    assert_eq!(db.rename_account("", " MisakaMikoto008 ")?, 3);
    assert_eq!(
        db.list_accounts()?
            .iter()
            .map(|a| (a.account_name.as_str(), a.match_count))
            .collect::<Vec<_>>(),
        [("MisakaMikoto008", 4)]
    );
    for id in ["null", "empty", "whitespace"] {
        let review = db.review(id)?.unwrap();
        assert_eq!(review.game.account_name, "MisakaMikoto008");
        assert_eq!(review.combat_events.len(), 3);
        assert_eq!(review.track_points.len(), 1);
        assert_eq!(review.ring_zones.len(), 1);
        assert!(review.stats.is_some());
    }
    Ok(())
}

#[test]
fn ranked_updates_backfill_account_without_overwriting_it() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("ranked", "Olympus");
    db.save(&review)?;
    assert!(db.update_match_ranked_stats_for_account(
        "ranked",
        None,
        None,
        None,
        Some(" xgboost "),
    )?);
    assert_eq!(db.review("ranked")?.unwrap().game.account_name, "xgboost");
    assert!(!db.update_match_ranked_stats_for_account(
        "ranked",
        None,
        None,
        None,
        Some("MisakaMikoto008"),
    )?);
    review.game.account_name.clear();
    db.save(&review)?;
    assert_eq!(db.review("ranked")?.unwrap().game.account_name, "xgboost");
    let deserialized: Match = serde_json::from_str(
        r#"{"id":"json","started_at":0,"ended_at":null,"map_name":"","mode":"","legend":"","video_path":null,"pack_id":null,"status":"","account_name":" MisakaMikoto008 "}"#,
    )
    .unwrap();
    assert_eq!(deserialized.account_name, "MisakaMikoto008");
    Ok(())
}

#[test]
fn rename_account_renames_and_merges_without_losing_match_data() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    for (id, account) in [
        ("typo", "MisakaMikoto6606"),
        ("correct", "MisakaMikoto008"),
        ("other", "xgboost"),
    ] {
        let mut review = sample(id, "Olympus");
        review.game.account_name = account.into();
        db.save(&review)?;
    }

    assert_eq!(
        db.rename_account(" MisakaMikoto6606 ", " MisakaMikoto008 ")?,
        1
    );
    let accounts = db.list_accounts()?;
    assert_eq!(
        accounts
            .iter()
            .map(|a| (a.account_name.as_str(), a.match_count))
            .collect::<Vec<_>>(),
        [("MisakaMikoto008", 2), ("xgboost", 1)]
    );
    let typo = db.review("typo")?.unwrap();
    assert_eq!(typo.game.account_name, "MisakaMikoto008");
    assert_eq!(typo.combat_events.len(), 3);
    assert_eq!(typo.track_points.len(), 1);
    assert_eq!(typo.ring_zones.len(), 1);

    assert_eq!(db.rename_account("MisakaMikoto008", "Renamed")?, 2);
    assert_eq!(
        db.list_for_account(Filter::default(), Some("Renamed"))?
            .len(),
        2
    );
    assert_eq!(db.review("other")?.unwrap().game.account_name, "xgboost");
    Ok(())
}

#[test]
fn implausible_ranked_stats_are_rejected_on_save_and_update() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("champion", "Olympus");
    let stats = review.stats.as_mut().unwrap();
    stats.placement = Some(1);
    stats.kills = Some(3);
    stats.assists = Some(10);
    stats.rp_delta = Some(-8);
    stats.rank_tier = Some("白金 I".into());
    stats.rank_points = Some(203);
    db.save(&review)?;
    let stats = db.stats("champion")?.unwrap();
    assert_eq!((stats.rp_delta, stats.rank_points), (None, None));

    assert!(!db.update_match_ranked_stats("champion", Some("白金 I"), Some(203), Some(-8),)?);
    assert!(db.update_match_ranked_stats("champion", Some("钻石 IV"), Some(11203), Some(203),)?);
    Ok(())
}

#[test]
fn multi_actor_tracks_persist_and_never_pollute_personal_drop_heatmaps() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("spectator", "Olympus");
    review.game.teammate_1_name = Some("AlphaOne".into());
    review.game.teammate_2_name = Some("BravoTwo".into());
    review.track_points.extend([
        TrackPoint {
            timestamp_ms: 20,
            map_x: 800.,
            map_y: 900.,
            actor: "teammate_1".into(),
            ..Default::default()
        },
        TrackPoint {
            timestamp_ms: 30,
            map_x: 900.,
            map_y: 950.,
            actor: "teammate_2".into(),
            segment_id: 2,
            ..Default::default()
        },
        TrackPoint {
            timestamp_ms: 40,
            map_x: 104.,
            map_y: 105.,
            actor: "self".into(),
            segment_id: 1,
            ..Default::default()
        },
    ]);
    db.save(&review)?;
    assert_eq!(db.review("spectator")?, Some(review));
    let drops = db.landing_spots_for_account("Olympus", None)?;
    assert_eq!(drops.len(), 1);
    assert_eq!(
        (drops[0].map_x, drops[0].map_y, drops[0].count),
        (103., 104., 1)
    );
    assert_eq!(db.heatmap("Olympus")?.len(), 3);
    Ok(())
}

#[test]
fn review_migration_and_manual_match_details_round_trip() -> rusqlite::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let mut db = Store::open(&path)?;
    let mut review = sample("review", "未知地图");
    review.game.needs_review = true;
    review.game.review_note = Some("未识别到地图".into());
    review.game.review_snapshot_path = Some("snapshots/review.jpg".into());
    db.save(&review)?;
    drop(db);

    let mut db = Store::open(&path)?;
    assert_eq!(
        db.review("review")?.unwrap().game.review_note,
        review.game.review_note
    );
    let details = MatchDetails {
        map_name: "风暴点".into(),
        legend: "恶灵".into(),
        placement: Some(2),
        kills: Some(6),
        assists: Some(3),
        knocks: Some(7),
        damage: Some(1800),
        rank_tier: Some("Platinum I".into()),
        rank_points: Some(11450),
        rp_delta: Some(128),
        account_name: " MisakaMikoto008 ".into(),
    };
    assert!(db.update_match_details("review", &details)?);
    assert!(!db.update_match_details("missing", &details)?);
    drop(db);

    let mut db = Store::open(&path)?;
    let saved = db.review("review")?.unwrap();
    assert_eq!(saved.game.map_name, "风暴点");
    assert_eq!(saved.game.legend, "恶灵");
    assert_eq!(saved.game.account_name, "MisakaMikoto008");
    assert!(!saved.game.needs_review);
    assert_eq!(saved.game.review_note, None);
    assert_eq!(
        saved.game.review_snapshot_path.as_deref(),
        Some("snapshots/review.jpg")
    );
    let stats = saved.stats.unwrap();
    assert_eq!(
        (
            stats.placement,
            stats.kills,
            stats.assists,
            stats.knocks,
            stats.damage
        ),
        (Some(2), Some(6), Some(3), Some(7), Some(1800))
    );
    assert_eq!(
        (
            stats.rank_tier.as_deref(),
            stats.rank_points,
            stats.rp_delta
        ),
        (Some("Platinum I"), Some(11450), Some(128))
    );
    Ok(())
}

fn hwapex_binding(account_name: &str) -> HwapexBinding {
    HwapexBinding {
        origin: "http://localhost:18080".into(),
        user_id: "7".into(),
        local_account_name: account_name.into(),
        remote_account_id: "05c2de62-d548-42f6-9442-48d189a1a2b8".into(),
        remote_account_name: account_name.into(),
        sync_rank: true,
        is_primary: false,
        is_published: false,
        updated_at: 0,
    }
}

#[test]
fn hwapex_outbox_is_idempotent_and_survives_match_replacement() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    db.upsert_hwapex_binding(&hwapex_binding("MisakaMikoto008"))?;
    let mut review = sample("ranked-live", "Storm Point");
    review.game.account_name = "MisakaMikoto008".into();
    review.game.started_at = 1_700_000_000_000;
    review.game.ended_at = Some(1_700_000_100_000);

    db.save(&review)?;
    let first = db
        .next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
        .unwrap();
    assert_eq!(first.revision, 1);
    assert!(uuid::Uuid::parse_str(&first.client_match_uuid).is_ok());
    let payload: serde_json::Value = serde_json::from_str(&first.payload_json).unwrap();
    assert_eq!(payload["capture"], "live");
    assert_eq!(payload["division"], 3);
    assert_eq!(payload["started_at"], "2023-11-14T22:13:20Z");

    db.save(&review)?;
    let unchanged = db
        .next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
        .unwrap();
    assert_eq!(unchanged.revision, 1);
    assert_eq!(unchanged.payload_digest, first.payload_digest);

    review.stats.as_mut().unwrap().rank_points = Some(13218);
    review.stats.as_mut().unwrap().rp_delta = Some(68);
    db.save(&review)?;
    let changed = db
        .next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
        .unwrap();
    assert_eq!(changed.revision, 2);
    assert_eq!(changed.local_match_id, "ranked-live");
    assert_ne!(changed.payload_digest, first.payload_digest);
    Ok(())
}

#[test]
fn hwapex_outbox_waits_for_binding_rank_and_live_eligibility() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("ranked-late", "Olympus");
    review.game.account_name = "MisakaMikoto6606".into();
    review.stats = Some(Stats::default());
    db.save(&review)?;
    db.upsert_hwapex_binding(&hwapex_binding("MisakaMikoto6606"))?;
    assert!(
        db.next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
            .is_none()
    );

    assert!(db.update_match_ranked_stats(
        "ranked-late",
        Some("Diamond III"),
        Some(12_000),
        Some(86),
    )?);
    assert_eq!(
        db.next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
            .unwrap()
            .revision,
        1
    );

    let mut demo = sample("demo-1", "Olympus");
    demo.game.account_name = "MisakaMikoto6606".into();
    db.save(&demo)?;
    assert_eq!(
        db.hwapex_outbox_summary("http://localhost:18080", "7")?
            .pending_count,
        1
    );
    Ok(())
}

#[test]
fn outbox_rechecks_provenance_binding_and_revision() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut binding = hwapex_binding("Local");
    let mut review = sample("m", "map");
    review.game.account_name = "Local".into();
    db.upsert_hwapex_binding(&binding)?;
    let next = |db: &Store| db.next_hwapex_outbox_job("http://localhost:18080", "7", 0);
    for capture in ["import", "demo", "unknown"] {
        review.game.capture = capture.into();
        db.save(&review)?;
        assert!(next(&db)?.is_none());
    }
    review.game.capture = "live".into();
    db.save(&review)?;
    let old = next(&db)?.unwrap();
    db.reconcile_hwapex_job(&old, 22)?;
    assert!(!db.mark_hwapex_synced(&old, 1)?);
    binding.remote_account_id = "another".into();
    db.upsert_hwapex_binding(&binding)?;
    assert!(next(&db)?.is_none());
    db.save(&review)?;
    assert!(!db.mark_hwapex_synced(&old, 1)?);
    assert_eq!(next(&db)?.unwrap().remote_account_id, "another");
    db.apply_lobby_differential("m", "Platinum I", 11450, 128)?;
    assert!(next(&db)?.is_none());
    db.save(&review)?;
    db.delete_account("Local")?;
    assert!(next(&db)?.is_none());
    assert!(
        db.hwapex_bindings("http://localhost:18080", "7")?
            .is_empty()
    );
    Ok(())
}

#[test]
fn manual_review_is_authoritative_and_preserves_other_notes() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut r = sample("manual", "map");
    r.game.account_name = "A".into();
    r.game.needs_review = true;
    r.game.review_note = Some("缺少伤害".into());
    db.save(&r)?;
    db.apply_lobby_differential("manual", "白金 I", 11450, 128)?;
    assert_eq!(
        db.review("manual")?.unwrap().game.review_note.as_deref(),
        Some("缺少伤害；排位分待核对")
    );
    db.apply_lobby_differential("manual", "白金 I", 11450, 128)?;
    assert_eq!(
        db.review("manual")?.unwrap().game.review_note.as_deref(),
        Some("缺少伤害")
    );
    db.upsert_hwapex_binding(&hwapex_binding("A"))?;
    r.game.needs_review = false;
    db.save(&r)?;
    let mut details = MatchDetails {
        map_name: "map".into(),
        legend: "Ash".into(),
        placement: None,
        kills: None,
        assists: None,
        knocks: None,
        damage: None,
        rank_tier: Some("白金 I".into()),
        rank_points: Some(800),
        rp_delta: Some(10),
        account_name: "B".into(),
    };
    assert!(db.update_match_details("manual", &details).is_err());
    details.rank_points = Some(11450);
    db.update_match_details("manual", &details)?;
    assert!(
        db.next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
            .is_none()
    );
    assert!(db.apply_lobby_differential("manual", "白金 I", 11480, 30)?);
    assert!(!db.update_match_ranked_stats("manual", None, None, Some(32))?);
    db.backfill_session_account(&["manual".into()], "C")?;
    let saved = db.review("manual")?.unwrap();
    assert!(saved.game.edited);
    assert_eq!(saved.game.account_name, "B");
    assert_eq!(saved.stats.unwrap().rp_delta, Some(10));
    Ok(())
}

#[test]
fn unchanged_lobby_total_is_not_ranked_evidence() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut r = sample("casual", "map");
    r.game.mode = "unknown".into();
    r.stats = Some(Stats::default());
    db.save(&r)?;
    assert!(!db.apply_lobby_differential("casual", "Platinum I", 11450, 0)?);
    let saved = db.review("casual")?.unwrap();
    assert_eq!(saved.game.mode, "unknown");
    assert!(saved.stats.unwrap().rp_delta.is_none());
    Ok(())
}

#[test]
fn rename_and_delete_revoke_pending_jobs() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    db.upsert_hwapex_binding(&hwapex_binding("A"))?;
    let mut r = sample("local", "map");
    r.game.account_name = "A".into();
    db.save(&r)?;
    let origin = "http://localhost:18080";
    let first = db.next_hwapex_outbox_job(origin, "7", 0)?.unwrap();
    db.delete("local")?;
    assert_eq!(db.hwapex_outbox_summary(origin, "7")?.pending_count, 0);
    assert!(!db.mark_hwapex_synced(&first, 1)?);
    db.save(&r)?;
    db.rename_account("A", "B")?;
    assert_eq!(db.hwapex_outbox_summary(origin, "7")?.pending_count, 0);
    assert!(!db.review("local")?.unwrap().game.edited);
    assert_eq!(
        db.review("local")?.unwrap().game.manual_locks,
        "account_name"
    );
    Ok(())
}

#[test]
fn new_principal_is_the_only_destination_for_local_account() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut binding = hwapex_binding("Local");
    db.upsert_hwapex_binding(&binding)?;
    let mut r = sample("acct", "map");
    r.game.account_name = "Local".into();
    db.save(&r)?;
    let old = db.next_hwapex_outbox_job(&binding.origin, "7", 0)?.unwrap();
    binding.user_id = "8".into();
    db.upsert_hwapex_binding(&binding)?;
    assert!(
        db.next_hwapex_outbox_job(&binding.origin, "7", 0)?
            .is_none()
    );
    db.save(&r)?;
    assert!(!db.mark_hwapex_synced(&old, 1)?);
    assert!(
        db.next_hwapex_outbox_job(&binding.origin, "8", 0)?
            .is_some()
    );
    Ok(())
}

#[test]
fn lobby_replaces_pre_match_badge_and_balance_together() -> rusqlite::Result<()> {
    for (before, start, after, end, division) in [
        ("白金 I", 11740, "Diamond IV", 11760, 4),
        ("钻石 IV", 11740, "Platinum I", 11720, 1),
        ("钻石 IV", 12740, "Diamond III", 12760, 3),
    ] {
        let mut db = Store::open(":memory:")?;
        let binding = hwapex_binding("A");
        db.upsert_hwapex_binding(&binding)?;
        let mut r = sample("ranked", "map");
        r.game.account_name = "A".into();
        r.game.needs_review = true;
        r.game.review_note = Some("排位分待核对".into());
        r.stats = Some(Stats {
            rank_tier: Some(before.into()),
            ..Default::default()
        });
        db.save(&r)?;
        let next = |db: &Store| db.next_hwapex_outbox_job(&binding.origin, &binding.user_id, 0);
        assert!(next(&db)?.is_none());
        assert!(db.apply_lobby_differential("ranked", after, end, end - start)?);
        let row = db.review("ranked")?.unwrap();
        assert!(!row.game.needs_review && row.game.review_note.is_none());
        let stats = row.stats.unwrap();
        assert_eq!(stats.rank_tier.as_deref(), Some(after));
        assert_eq!(
            (stats.rank_points, stats.rp_delta),
            (Some(end), Some(end - start))
        );
        let job = next(&db)?.unwrap();
        let payload: serde_json::Value = serde_json::from_str(&job.payload_json).unwrap();
        assert_eq!(payload["rank_tier"], after);
        assert_eq!(payload["rank_points"], end);
        assert_eq!(payload["division"], division);
        assert_eq!(payload["rp_delta"], end - start);
        assert_eq!(payload["needs_review"], false);
        for uncertain in ["", "未知", "Diamond", "Diamond II"] {
            db.apply_lobby_differential("ranked", uncertain, end, end - start)?;
            let row = db.review("ranked")?.unwrap();
            assert!(row.game.needs_review);
            assert_eq!(row.game.review_note.as_deref(), Some("排位分待核对"));
            assert_eq!(row.stats.unwrap().rank_tier.as_deref(), Some(after));
            assert!(next(&db)?.is_none());
        }
    }
    Ok(())
}

#[test]
fn trusted_total_rp_replaces_a_contradictory_stored_division() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("rank-consistency", "World's Edge");
    review.stats = Some(Stats {
        rank_tier: Some("钻石 III".into()),
        rank_points: Some(11792),
        ..Default::default()
    });
    db.save(&review)?;
    let stats = db.stats("rank-consistency")?.unwrap();
    assert_eq!(stats.rank_tier.as_deref(), Some("钻石 IV"));
    assert_eq!(stats.rank_points, Some(11792));

    assert!(!db.update_match_ranked_stats("rank-consistency", Some("钻石 III"), None, None,)?);
    let stats = db.stats("rank-consistency")?.unwrap();
    assert_eq!(stats.rank_tier.as_deref(), Some("钻石 IV"));
    assert_eq!(stats.rank_points, Some(11792));
    Ok(())
}

#[test]
fn verified_delta_survives_unverified_updates_and_conflicts_stay_reviewed() -> rusqlite::Result<()>
{
    let mut db = Store::open(":memory:")?;
    db.upsert_hwapex_binding(&hwapex_binding("A"))?;
    let mut review = sample("verified-priority", "map");
    review.game.account_name = "A".into();
    review.game.rp_source = "verified_ranked_page".into();
    review.stats = Some(Stats {
        rp_delta: Some(80),
        ..Default::default()
    });
    db.save(&review)?;
    assert!(!db.update_match_ranked_stats_with_source_for_account(
        "verified-priority",
        None,
        None,
        Some(8),
        None,
        "ranked_breakdown",
        false,
    )?);
    assert_eq!(db.stats("verified-priority")?.unwrap().rp_delta, Some(80));
    assert_eq!(
        db.review("verified-priority")?.unwrap().game.rp_source,
        "verified_ranked_page"
    );
    db.apply_lobby_differential("verified-priority", "钻石 IV", 12060, 70)?;
    assert_eq!(db.stats("verified-priority")?.unwrap().rp_delta, Some(80));

    assert!(!db.update_match_ranked_stats_with_source_for_account(
        "verified-priority",
        Some("钻石 IV"),
        Some(12060),
        Some(8),
        None,
        "ranked_breakdown",
        true,
    )?);
    let conflicted = db.review("verified-priority")?.unwrap();
    assert!(conflicted.game.needs_review);
    assert_eq!(conflicted.game.review_note.as_deref(), Some("排位分待核对"));
    assert_eq!(conflicted.stats.unwrap().rp_delta, Some(80));
    assert_eq!(conflicted.game.rp_source, "verified_ranked_page");
    assert!(
        db.next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
            .is_none()
    );
    Ok(())
}

#[test]
fn verified_ranked_page_never_lets_lobby_diff_replace_its_delta() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("verified", "map");
    review.game.account_name = "A".into();
    review.stats = Some(Stats::default());
    db.save(&review)?;
    assert!(db.update_match_ranked_stats("verified", Some("白金 I"), Some(11740), Some(128),)?);
    assert!(db.apply_lobby_differential("verified", "钻石 IV", 11760, 20)?);
    let saved = db.review("verified")?.unwrap();
    assert_eq!(saved.game.rp_source, "verified_ranked_page");
    assert_eq!(saved.stats.as_ref().unwrap().rp_delta, Some(128));
    assert_eq!(saved.stats.as_ref().unwrap().rank_points, Some(11740));
    assert_eq!(saved.stats.unwrap().rank_tier.as_deref(), Some("白金 I"));
    assert!(saved.game.needs_review);
    Ok(())
}

fn gap_match(id: &str, account: &str, started_at: i64, delta: Option<i64>) -> Review {
    let mut review = sample(id, "map");
    review.game.account_name = account.into();
    review.game.started_at = started_at;
    review.game.ended_at = Some(started_at + 40);
    if delta.is_some() {
        review.game.rp_source = "verified_ranked_page".into();
    }
    review.stats = Some(Stats {
        rp_delta: delta,
        ..Default::default()
    });
    review
}

#[test]
fn unknown_match_blocks_gap_backfill_and_outbox() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    db.upsert_hwapex_binding(&hwapex_binding("A"))?;
    let mut missing = gap_match("missing-unknown", "A", 200, None);
    missing.game.needs_review = true;
    missing.game.review_note = Some("排位分待核对".into());
    let mut unknown = gap_match("unknown-mode", "A", 200, None);
    unknown.game.mode = "未知".into();
    unknown.stats = Some(Stats {
        rank_tier: None,
        rank_points: None,
        ..Default::default()
    });
    db.save(&missing)?;
    db.save(&unknown)?;
    db.record_lobby_rank("A", "Platinum II", 10000, 50)?;
    db.record_lobby_rank("A", "Platinum II", 10100, 400)?;
    let saved = db.review("missing-unknown")?.unwrap();
    assert_eq!(saved.stats.unwrap().rp_delta, None);
    assert!(saved.game.needs_review);
    assert_eq!(saved.game.review_note.as_deref(), Some("排位分待核对"));
    assert!(
        db.next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
            .is_none()
    );
    assert_eq!(
        db.latest_lobby_rank("A")?,
        Some(("Platinum II".into(), 10100, 400))
    );
    assert!(!db.record_lobby_rank("A", "Platinum II", 10100, 500)?);
    assert_eq!(
        db.latest_lobby_rank("A")?,
        Some(("Platinum II".into(), 10100, 500))
    );
    Ok(())
}

#[test]
fn lobby_history_backfills_only_one_unprotected_same_major_gap() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut missing = gap_match("missing", "A", 200, None);
    missing.game.needs_review = true;
    missing.game.review_note = Some("缺少伤害；排位分待核对".into());
    let mut unfinished = gap_match("unfinished", "F", 200, None);
    unfinished.game.ended_at = None;
    unfinished.game.status = "recording".into();
    for review in [
        gap_match("known-before", "A", 100, Some(20)),
        missing,
        gap_match("known-after", "A", 300, Some(-10)),
        gap_match("other-account", "B", 200, None),
        gap_match("multi-a", "C", 100, None),
        gap_match("multi-b", "C", 200, None),
        gap_match("cross-major", "D", 200, None),
        gap_match("out-of-range", "E", 200, None),
        unfinished,
    ] {
        db.save(&review)?;
    }
    db.record_lobby_rank("A", "Platinum II", 10000, 50)?;
    db.record_lobby_rank("A", "Platinum II", 10100, 400)?;
    let saved = db.review("missing")?.unwrap();
    assert_eq!(saved.stats.unwrap().rp_delta, Some(90));
    assert_eq!(saved.game.rp_source, "lobby_diff");
    assert_eq!(saved.game.review_note.as_deref(), Some("缺少伤害"));
    assert!(saved.game.needs_review);
    assert_eq!(db.stats("other-account")?.unwrap().rp_delta, None);

    db.record_lobby_rank("C", "Platinum II", 10000, 50)?;
    db.record_lobby_rank("C", "Platinum II", 10050, 400)?;
    assert_eq!(db.stats("multi-a")?.unwrap().rp_delta, None);
    assert_eq!(db.stats("multi-b")?.unwrap().rp_delta, None);

    db.record_lobby_rank("D", "Platinum I", 11000, 50)?;
    db.record_lobby_rank("D", "Diamond IV", 11800, 400)?;
    assert_eq!(db.stats("cross-major")?.unwrap().rp_delta, None);

    db.record_lobby_rank("E", "Platinum II", 10000, 50)?;
    db.record_lobby_rank("E", "Platinum I", 10800, 400)?;
    assert_eq!(db.stats("out-of-range")?.unwrap().rp_delta, None);

    db.record_lobby_rank("F", "Platinum II", 10000, 50)?;
    db.record_lobby_rank("F", "Platinum II", 10100, 400)?;
    assert_eq!(db.stats("unfinished")?.unwrap().rp_delta, None);
    assert_eq!(
        db.latest_lobby_rank("A")?,
        Some(("Platinum II".into(), 10100, 400))
    );
    Ok(())
}

#[test]
fn seven_match_badge_sequence_is_continuous_and_backfills_total_rp() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let account = "MisakaMikoto6603";
    let mut points = 8500;
    let mut at = 1000;
    db.record_lobby_rank(account, "白金 IV", points, at)?;
    let badges = [
        "白金 II",
        "白金 II",
        "白金 II",
        "白金 II",
        "黄金 I",
        "白金 IV",
        "白金 IV",
    ];
    for (index, (badge, delta)) in badges
        .into_iter()
        .zip([
            Some(-48),
            Some(-30),
            Some(-48),
            Some(-4),
            Some(-48),
            None,
            Some(-42),
        ])
        .enumerate()
    {
        at += 1000;
        let id = format!("match-{index}");
        let mut review = gap_match(&id, account, at, delta);
        review.game.session_start_ms = Some(0);
        review.game.rp_source = "legend_select_badge".into();
        review.stats.as_mut().unwrap().rank_tier = Some(badge.into());
        review.game.ended_at = Some(at + 400);
        db.save(&review)?;
        if let Some(delta) = delta {
            points += delta;
        }
        assert_eq!(
            db.stats(&id)?,
            Some(Stats {
                rp_delta: delta,
                rank_tier: Some("白金 IV".into()),
                rank_points: delta.map(|_| points),
                ..Default::default()
            }),
            "match {index}"
        );

        let lobby_delta = delta.unwrap_or(20);
        if delta.is_none() {
            points += 20;
        }
        at += 500;
        db.record_lobby_rank(account, "白金 IV", points, at)?;
        db.apply_lobby_differential(&id, "白金 IV", points, lobby_delta)?;
        let saved = db.stats(&id)?.unwrap();
        assert_eq!(saved.rank_tier.as_deref(), Some("白金 IV"));
        assert_eq!(saved.rank_points, Some(points));
    }

    let mut demotion = gap_match("demotion", "demotion-account", 2000, Some(-48));
    demotion.game.session_start_ms = Some(0);
    demotion.game.rp_source = "legend_select_badge".into();
    demotion.stats.as_mut().unwrap().rank_tier = Some("白金 II".into());
    db.record_lobby_rank("demotion-account", "白金 IV", 8260, 1000)?;
    db.save(&demotion)?;
    let saved = db.stats("demotion")?.unwrap();
    assert_eq!(saved.rank_tier.as_deref(), Some("黄金 I"));
    assert_eq!(saved.rank_points, Some(8212));
    Ok(())
}

#[test]
fn ranked_text_outranks_a_stale_badge_anchor() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    db.record_lobby_rank("A", "白金 IV", 8500, 1000)?;
    let mut text = gap_match("text", "A", 2000, Some(-48));
    text.game.rp_source = "ranked_breakdown".into();
    text.stats.as_mut().unwrap().rank_tier = Some("黄金 I".into());
    db.save(&text)?;
    let saved = db.stats("text")?.unwrap();
    assert_eq!(saved.rank_tier.as_deref(), Some("黄金 I"));
    assert_eq!(saved.rank_points, None);
    db.apply_lobby_differential("text", "白金 IV", 8452, -48)?;
    assert_eq!(db.stats("text")?.unwrap().rank_points, Some(8452));

    db.update_match_ranked_stats_with_source_for_account(
        "text",
        Some("白金 III"),
        None,
        Some(100),
        None,
        "ranked_breakdown",
        false,
    )?;
    let saved = db.stats("text")?.unwrap();
    assert_eq!(saved.rank_tier.as_deref(), Some("白金 III"));
    assert_eq!(saved.rank_points, None);
    Ok(())
}

#[test]
fn late_ranked_read_and_manual_edit_recompute_review_and_lock_fields() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = gap_match("late", "A", 100, None);
    review.game.needs_review = true;
    review.game.review_note = Some("缺少伤害；排位分待核对".into());
    db.save(&review)?;
    assert!(db.update_match_ranked_stats("late", None, None, Some(55))?);
    assert_eq!(
        db.review("late")?.unwrap().game.review_note.as_deref(),
        Some("缺少伤害；排位分待核对")
    );
    assert!(db.update_match_ranked_stats_with_source_for_account(
        "late",
        None,
        None,
        Some(55),
        None,
        "verified_ranked_page",
        false
    )?);
    let saved = db.review("late")?.unwrap();
    assert!(saved.game.needs_review);
    assert_eq!(saved.game.review_note.as_deref(), Some("缺少伤害"));

    let details = MatchDetails {
        map_name: "map".into(),
        legend: "Ash".into(),
        placement: None,
        kills: None,
        assists: None,
        knocks: None,
        damage: None,
        rank_tier: Some("Platinum II".into()),
        rank_points: Some(10000),
        rp_delta: Some(55),
        account_name: "A".into(),
    };
    db.update_match_details("late", &details)?;
    let saved = db.review("late")?.unwrap();
    assert_eq!(saved.game.rp_source, "manual");
    assert!(
        saved
            .game
            .manual_locks
            .split(',')
            .any(|field| field == "rp_delta")
    );
    assert!(!saved.game.needs_review);
    assert!(db.apply_lobby_differential("late", "Platinum II", 10050, -5)?);
    assert_eq!(saved.stats.unwrap().rp_delta, Some(55));
    Ok(())
}

#[test]
fn reopened_lobby_does_not_fill_yesterdays_gap() -> rusqlite::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let mut db = Store::open(&path)?;
    db.record_lobby_rank("A", "Platinum II", 10000, 50)?;
    let mut missing = gap_match("old", "A", 200, None);
    missing.game.needs_review = true;
    missing.game.review_note = Some("排位分待核对".into());
    db.save(&missing)?;
    drop(db);
    let mut db = Store::open(&path)?;
    db.save(&gap_match("today", "A", 86400000, Some(30)))?;
    db.upsert_hwapex_binding(&hwapex_binding("A"))?;
    db.record_lobby_rank("A", "Platinum II", 10100, 86400100)?;
    let old = db.review("old")?.unwrap();
    assert!(old.game.needs_review);
    assert_eq!(old.stats.unwrap().rp_delta, None);
    assert!(
        db.next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
            .is_none()
    );
    Ok(())
}

#[test]
fn full_rank_form_round_trip() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    for (version, tier, points) in [
        ("current_v2", "Platinum II", 10200),
        ("legacy_v1", "Platinum I", 10450),
    ] {
        let mut row = sample(version, "map");
        row.game.rank_table_version = version.into();
        row.stats = Some(Stats {
            rank_tier: Some(tier.into()),
            rank_points: Some(points),
            ..Default::default()
        });
        db.save(&row)?;
        let legacy = version == "legacy_v1";
        let details:MatchDetails=serde_json::from_value(serde_json::json!({"map_name":"map","legend":"Alter","placement":null,"kills":4,"assists":null,"knocks":null,"damage":null,"rank_tier":legacy.then_some(tier),"rank_points":legacy.then_some(points),"rp_delta":null,"account_name":"A"})).unwrap();
        db.replace_match_details(version, &details)?;
        let stats = db.stats(version)?.unwrap();
        assert_eq!(
            (stats.rank_tier.as_deref(), stats.rank_points),
            (legacy.then_some(tier), legacy.then_some(points))
        );
    }
    Ok(())
}

#[test]
fn dirty_legend_patch_preserves_late_rank_and_detects_dirty_field_conflicts() -> rusqlite::Result<()>
{
    let mut db = Store::open(":memory:")?;
    let mut review = sample("dirty", "Olympus");
    review.stats = Some(Stats {
        placement: Some(3),
        kills: Some(3),
        ..Default::default()
    });
    db.save(&review)?;
    let stale = db.review("dirty")?.unwrap();
    let base = details(&stale);
    assert!(db.update_match_ranked_stats("dirty", Some("Platinum II"), Some(10_000), Some(80),)?);

    db.patch_match_details(
        "dirty",
        &MatchDetailsPatch {
            base: base.clone(),
            legend: Some("Loba".into()),
            ..Default::default()
        },
    )?;
    let saved = db.review("dirty")?.unwrap();
    assert_eq!(saved.game.legend, "Loba");
    assert_eq!(saved.game.manual_locks, "legend");
    assert_eq!(saved.game.rp_source, "verified_ranked_page");
    let stats = saved.stats.unwrap();
    assert_eq!(stats.rank_tier.as_deref(), Some("Platinum II"));
    assert_eq!(
        (stats.rank_points, stats.rp_delta),
        (Some(10_000), Some(80))
    );

    assert!(
        db.patch_match_details(
            "dirty",
            &MatchDetailsPatch {
                base: base.clone(),
                rank_points: Some(Some(9_000)),
                ..Default::default()
            },
        )
        .is_err()
    );
    assert_eq!(db.stats("dirty")?.unwrap().rank_points, Some(10_000));
    assert!(db.update_match_ranked_stats("dirty", Some("Platinum II"), Some(10_050), Some(80),)?);
    assert_eq!(db.stats("dirty")?.unwrap().rank_points, Some(10_050));

    let current = details(&db.review("dirty")?.unwrap());
    db.patch_match_details(
        "dirty",
        &MatchDetailsPatch {
            base: current,
            rank_tier: Some(None),
            rank_points: Some(None),
            ..Default::default()
        },
    )?;
    let cleared = db.stats("dirty")?.unwrap();
    assert_eq!((cleared.rank_tier, cleared.rank_points), (None, None));
    Ok(())
}

#[test]
fn account_rename_locks_only_identity_and_keeps_rank_backfill_enabled() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("rename-rank", "Olympus");
    review.game.account_name = "Old".into();
    review.stats = Some(Stats::default());
    db.save(&review)?;
    assert_eq!(db.rename_account("Old", "New")?, 1);
    let saved = db.review("rename-rank")?.unwrap();
    assert!(!saved.game.edited);
    assert_eq!(saved.game.manual_locks, "account_name");
    assert!(db.update_match_ranked_stats(
        "rename-rank",
        Some("Platinum II"),
        Some(10_000),
        Some(80),
    )?);
    assert_eq!(
        db.backfill_session_account(&["rename-rank".into()], "Other")?,
        0
    );
    assert_eq!(db.review("rename-rank")?.unwrap().game.account_name, "New");
    Ok(())
}

#[test]
fn squad_members_round_trip_and_empty_legacy_reviews() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut review = sample("squad", "Olympus");
    review.squad_members = vec![
        SquadMember {
            player_name: "Local".into(),
            legend: Some("Wraith".into()),
            is_local: true,
            kills: Some(5),
            assists: Some(2),
            knocks: Some(3),
            damage: Some(1800),
            survival_time_s: Some(788),
        },
        SquadMember {
            player_name: "Teammate".into(),
            is_local: false,
            kills: Some(1),
            damage: Some(340),
            ..Default::default()
        },
    ];
    db.save(&review)?;
    assert_eq!(
        db.review("squad")?.unwrap().squad_members,
        review.squad_members
    );
    assert_eq!(
        serde_json::to_value(review).unwrap()["squad_members"][0]["survival_time_s"],
        788
    );
    Ok(())
}

#[test]
fn explicit_non_ranked_matches_never_write_or_sync_rp() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    db.upsert_hwapex_binding(&hwapex_binding("A"))?;
    for mode in ["pubs", "mixtape", "ltm"] {
        let mut review = gap_match(mode, "A", 200, None);
        review.game.mode = mode.into();
        review.game.rp_source = "legend_select_badge".into();
        review.game.needs_review = true;
        review.game.review_note = Some("排位分待核对".into());
        review.stats = Some(Stats {
            kills: Some(2),
            damage: Some(500),
            rank_tier: Some("白金 IV".into()),
            rp_delta: Some(0),
            ..Default::default()
        });
        db.save(&review)?;
        assert_eq!(db.review(mode)?.unwrap().game.mode, mode);
        assert!(
            !db.update_match_ranked_stats(mode, Some("Platinum II"), Some(10000), Some(100))?,
            "{mode}"
        );
        assert!(!db.apply_lobby_differential(mode, "白金 IV", 8470, 0)?);
        assert!(!db.apply_lobby_differential(mode, "Platinum II", 10000, 100)?);
        let saved = db.review(mode)?.unwrap();
        assert_eq!(saved.stats.unwrap().rp_delta, None);
        assert!(!saved.game.needs_review);
        assert_eq!(saved.game.review_note, None);
        assert!(
            db.next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
                .is_none()
        );
    }
    let mut ranked = gap_match("ranked-account", "A", 100, Some(50));
    ranked.stats = Some(Stats {
        rp_delta: Some(50),
        rank_tier: Some("Platinum II".into()),
        rank_points: Some(10000),
        ..Default::default()
    });
    db.save(&ranked)?;
    db.save(&gap_match("ranked-gap", "A", 60, None))?;
    let account = db
        .list_accounts()?
        .into_iter()
        .find(|account| account.account_name == "A")
        .unwrap();
    assert_eq!(account.latest_rank_tier.as_deref(), Some("Platinum II"));
    assert_eq!(account.latest_rank_points, Some(10000));
    db.record_lobby_rank("A", "Platinum II", 10000, 50)?;
    db.record_lobby_rank("A", "Platinum II", 10100, 400)?;
    assert_eq!(db.stats("ranked-gap")?.unwrap().rp_delta, Some(50));
    for mode in ["pubs", "mixtape", "ltm"] {
        assert_eq!(db.stats(mode)?.unwrap().rp_delta, None);
    }
    Ok(())
}

#[test]
fn bookmarks_persist_with_labels_and_legacy_sidecars_merge_without_writes()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let database = dir.path().join("review.sqlite");
    let video = dir.path().join("match.mp4");
    std::fs::write(&video, b"video")?;
    std::fs::write(
        video.with_extension("bookmarks.json"),
        serde_json::to_vec(&vec![
            (12_000u64, "残局".to_owned()),
            (22_000u64, "残局".to_owned()),
            (12_000u64, "残局".to_owned()),
        ])?,
    )?;
    let mut review = sample("bookmarked", "Olympus");
    review.game.video_path = Some(video.to_string_lossy().into_owned());
    review.combat_events.clear();
    review.stats = Some(Stats {
        kills: Some(0),
        ..Default::default()
    });
    let mut db = Store::open(&database)?;
    db.save(&review)?;
    let saved = db.review("bookmarked")?.unwrap();
    let bookmarks: Vec<_> = saved
        .combat_events
        .iter()
        .filter(|event| event.kind == "bookmark")
        .collect();
    assert_eq!(bookmarks.len(), 2);
    assert_eq!(bookmarks[0].label.as_deref(), Some("残局"));
    assert!(bookmarks.iter().all(|event| !event.counted));
    assert_ne!(bookmarks[0].id, bookmarks[1].id);
    let stable_ids: Vec<_> = bookmarks.iter().map(|event| event.id.clone()).collect();

    drop(db);
    let raw = rusqlite::Connection::open(&database)?;
    raw.execute("DELETE FROM combat_events WHERE kind='bookmark'", [])?;
    drop(raw);
    let mut legacy = Store::open(&database)?;
    let merged = legacy.review("bookmarked")?.unwrap();
    assert_eq!(merged.combat_events.len(), 2);
    assert_eq!(
        merged
            .combat_events
            .iter()
            .map(|event| event.id.clone())
            .collect::<Vec<_>>(),
        stable_ids
    );
    drop(legacy);
    assert_eq!(
        rusqlite::Connection::open(&database)?.query_row(
            "SELECT COUNT(*) FROM combat_events WHERE kind='bookmark'",
            [],
            |row| row.get::<_, i64>(0),
        )?,
        0,
        "legacy review merge must be read-only"
    );
    Ok(())
}

#[test]
fn shared_import_preserves_original() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::open(dir.path().join("db"))?;
    let path = dir.path().join("a.mp4");
    std::fs::write(&path, b"original")?;
    for (id, start) in [("one", 0), ("two", 1200000)] {
        let mut r = sample(id, "map");
        r.game.capture = "import".into();
        r.game.video_start_ms = Some(start);
        r.game.video_path = Some(path.display().to_string());
        db.save(&r)?;
    }
    assert!(db.review("one")?.unwrap().game.shared_video);
    assert_eq!(db.delete_match_status("one", true)?, "protected");
    assert!(path.exists());
    assert_eq!(
        db.review("two")?.unwrap().game.video_start_ms,
        Some(1200000)
    );
    Ok(())
}

#[test]
fn missing_match_stops_anchor_and_estimates_cannot_sync() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    db.upsert_hwapex_binding(&hwapex_binding("A"))?;
    db.record_lobby_rank("A", "白金 IV", 8500, 100)?;
    let mut r = gap_match("first", "A", 200, Some(-30));
    r.game.rp_source = "ranked_breakdown".into();
    r.game.session_start_ms = Some(101);
    db.save(&r)?;
    assert_eq!(db.stats("first")?.unwrap().rank_points, None);
    db.save(&gap_match("gap", "A", 300, None))?;
    r.game.id = "next".into();
    r.game.session_start_ms = Some(1);
    r.game.started_at = 400;
    r.game.ended_at = Some(440);
    db.save(&r)?;
    assert_eq!(db.stats("next")?.unwrap().rank_points, None);
    assert_eq!(
        db.review("next")?.unwrap().game.rp_source,
        "ranked_breakdown"
    );
    db.record_lobby_rank("A", "白金 IV", 8500, 500)?;
    for (id, t, expected) in [("estimated", 600, Some(8470)), ("following", 700, None)] {
        r.game.id = id.into();
        r.game.started_at = t;
        r.game.ended_at = Some(t + 40);
        db.save(&r)?;
        assert_eq!(db.stats(id)?.unwrap().rank_points, expected);
    }
    db.update_match_ranked_stats_with_source_for_account(
        "estimated",
        Some("白金 IV"),
        None,
        Some(-30),
        None,
        "ranked_breakdown",
        false,
    )?;
    assert_eq!(
        db.review("estimated")?.unwrap().game.rp_source,
        "estimated_from_anchor"
    );
    assert!(
        db.next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
            .is_none()
    );
    Ok(())
}
#[test]
fn weak_page_cannot_replace_verified_tuple() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    let mut r = gap_match("verified", "A", 200, Some(80));
    let stats = r.stats.as_mut().unwrap();
    stats.rank_tier = Some("白金 IV".into());
    stats.rank_points = Some(8600);
    db.save(&r)?;
    assert!(!db.update_match_ranked_stats_with_source_for_account(
        "verified",
        Some("白金 II"),
        Some(9900),
        Some(-30),
        None,
        "ranked_breakdown",
        true
    )?);
    let saved = db.review("verified")?.unwrap();
    assert!(!saved.game.needs_review);
    assert_eq!(saved.stats, r.stats);
    Ok(())
}

#[test]
fn verified_delta_revokes_estimated_promotion() -> rusqlite::Result<()> {
    let mut db = Store::open(":memory:")?;
    db.upsert_hwapex_binding(&hwapex_binding("A"))?;
    db.record_lobby_rank("A", "黄金 I", 8230, 100)?;
    let mut r = gap_match("promotion", "A", 200, Some(80));
    r.game.session_start_ms = Some(1);
    r.game.rp_source = "ranked_breakdown".into();
    db.save(&r)?;
    let before = db.stats("promotion")?.unwrap();
    assert_eq!(before.rank_points, Some(8310));
    assert_eq!(before.rank_tier.as_deref(), Some("白金 IV"));
    db.update_match_ranked_stats_with_source_for_account(
        "promotion",
        None,
        None,
        Some(-55),
        None,
        "verified_ranked_page",
        false,
    )?;
    let after = db.stats("promotion")?.unwrap();
    assert_eq!(
        (after.rank_points, after.rank_tier, after.rp_delta),
        (None, None, Some(-55))
    );
    assert!(
        db.next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
            .is_none()
    );
    Ok(())
}

#[test]
fn uncertain_predecessor_blocks_older_lobby_anchor() -> rusqlite::Result<()> {
    for end in [None, Some(900001), Some(900000)] {
        let mut db = Store::open(":memory:")?;
        db.record_session_lobby_rank("A", "钻石 IV", 12040, 1000, None)?;
        let mut prev = sample("prev", "map");
        prev.game.account_name = "A".into();
        prev.game.started_at = 2000;
        prev.game.ended_at = end;
        prev.game.rp_source = "verified_ranked_page".into();
        prev.stats = Some(Stats {
            rank_points: Some(12060),
            rp_delta: Some(20),
            rank_tier: Some("钻石 IV".into()),
            ..Default::default()
        });
        db.save(&prev)?;
        let mut next = sample("next", "map");
        next.game.account_name = "A".into();
        next.game.started_at = 900000;
        next.game.ended_at = Some(1800000);
        next.game.session_start_ms = Some(100);
        next.game.rp_source = "ranked_breakdown".into();
        next.stats = Some(Stats {
            rp_delta: Some(20),
            ..Default::default()
        });
        db.save(&next)?;
        assert_eq!(
            db.stats("next")?.unwrap().rank_points,
            (end == Some(900000)).then_some(12080)
        );
    }
    Ok(())
}

#[test]
fn manual_rank_nulls_survive_sql_detail_and_summary() -> Result<(), Box<dyn std::error::Error>> {
    for field in ["rank_tier", "rank_points", "rp_delta"] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("review.sqlite");
        let mut db = Store::open(&path)?;
        let r = sample("clear", "Olympus");
        db.save(&r)?;
        let mut patch = MatchDetailsPatch {
            base: details(&db.review("clear")?.unwrap()),
            ..Default::default()
        };
        match field {
            "rank_tier" => patch.rank_tier = Some(None),
            "rank_points" => patch.rank_points = Some(None),
            _ => patch.rp_delta = Some(None),
        }
        assert!(db.patch_match_details("clear", &patch)?);
        drop(db);
        let raw = rusqlite::Connection::open(&path)?;
        let stored = raw.query_row(
            "SELECT rank_tier,rank_points,rp_delta FROM match_stats WHERE match_id='clear'",
            [],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            },
        )?;
        let expected = (
            (field != "rank_tier").then(|| "钻石 III".to_string()),
            (field != "rank_points").then_some(13110),
            (field != "rp_delta").then_some(-5),
        );
        assert_eq!(stored, expected);
        let mut db = Store::open(&path)?;
        for stats in [
            db.review("clear")?.unwrap().stats,
            db.list_summaries_for_account(Filter::default(), None)?
                .remove(0)
                .stats,
        ]
        .into_iter()
        .flatten()
        {
            assert_eq!(
                (stats.rank_tier, stats.rank_points, stats.rp_delta),
                expected
            );
        }
    }
    Ok(())
}
#[test]
fn shared_bookmarks_obey_half_open_source_windows() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("review.sqlite");
    let video = dir.path().join("long.mp4");
    let side = video.with_extension("bookmarks.json");
    std::fs::write(
        &side,
        br#"[[50000,"first"],[1200000,"start"],[1250000,"a"],[1250000,"b"],[1800000,"end"]]"#,
    )?;
    let mut db = Store::open(&path)?;
    for (id, start, end) in [
        ("one", Some(0), 1200000),
        ("two", Some(1200000), 600000),
        ("unknown", None, 600000),
    ] {
        let mut r = sample(id, "Olympus");
        r.game.video_path = Some(video.to_string_lossy().into_owned());
        r.game.video_start_ms = start;
        r.game.ended_at = Some(end);
        r.combat_events.clear();
        db.save(&r)?;
    }
    for sidecar in [true, false] {
        if !sidecar {
            std::fs::remove_file(&side)?;
            let raw = rusqlite::Connection::open(&path)?;
            raw.execute("INSERT INTO combat_events(match_id,id,timestamp_ms,kind,confidence,counted) VALUES('two','legacy',50000,'bookmark',1,0)",[])?;
        }
        for (id, expected) in [
            ("one", vec![50000]),
            ("two", vec![1200000, 1250000, 1250000]),
            ("unknown", vec![]),
        ] {
            let events = db.review(id)?.unwrap().combat_events;
            assert_eq!(
                events.iter().map(|e| e.timestamp_ms).collect::<Vec<_>>(),
                expected
            );
        }
    }
    Ok(())
}
