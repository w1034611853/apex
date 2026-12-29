use super::*;

fn legacy_db(path: &Path, version: usize) -> Result<Connection> {
    let db = Connection::open(path)?;
    for sql in &MIGRATIONS[..version] {
        db.execute_batch(sql)?;
    }
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA wal_autocheckpoint=0;
         INSERT INTO matches(id,started_at,status,map_name,mode,legend)
             VALUES('old',123,'complete','Olympus','ranked','Ash');
         INSERT INTO match_stats(match_id,kills) VALUES('old',4);
         INSERT INTO ring_zones(match_id,round,timestamp_ms,center_x,center_y,radius,kind,confidence)
             VALUES('old',1,15,21,22,400,'next',1);
         INSERT INTO hwapex_rank_outbox(local_match_id,origin,user_id,remote_account_id,
             client_match_uuid,payload_json,payload_digest)
             VALUES('old','origin','user','remote','uuid','{}','digest');",
    )?;
    Ok(db)
}

#[test]
fn current_schema_reads_while_another_connection_holds_write_lock() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let mut writer = Store::open(&path)?;
    writer.save(&Review {
        game: Match {
            id: "old".into(),
            ..Default::default()
        },
        ..Default::default()
    })?;
    writer
        .0
        .execute_batch("BEGIN IMMEDIATE; DELETE FROM matches;")?;
    assert_eq!(Store::open(&path)?.list(Filter::default())?[0].id, "old");
    assert!(!dir.path().join("review.sqlite.pre-v9.bak").exists());
    Ok(())
}

#[test]
fn upgrades_preserve_committed_wal_rows_and_old_schema_backup() -> Result<()> {
    for version in [7, 8] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("review.sqlite");
        let old = legacy_db(&path, version)?;
        assert!(
            dir.path()
                .join("review.sqlite-wal")
                .metadata()
                .unwrap()
                .len()
                > 0
        );
        let mut upgraded = Store::open(&path)?;
        assert_eq!(schema_version(&old)?, 12);
        let review = upgraded.review("old")?.unwrap();
        assert_eq!(review.game.account_name, "");
        assert_eq!(review.stats.unwrap().kills, Some(4));
        assert_eq!(review.ring_zones[0].source, "legacy");
        assert_eq!(review.ring_zones[0].radius, 400.);

        let backup = dir.path().join(format!("review.sqlite.pre-v{version}.bak"));
        let copy = Connection::open_with_flags(backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        assert_eq!(schema_version(&copy)?, version as i64);
        let fields = copy.query_row(
            "SELECT m.account_name,s.kills,r.radius,q.status FROM matches m
             JOIN match_stats s ON s.match_id=m.id JOIN ring_zones r ON r.match_id=m.id
             JOIN hwapex_rank_outbox q ON q.local_match_id=m.id WHERE m.id='old'",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )?;
        assert_eq!(fields, (String::new(), 4, 400., "pending".into()));
        assert!(copy.prepare("SELECT source FROM ring_zones").is_err());
    }
    Ok(())
}

#[test]
fn v9_upgrade_adds_provenance_locks_and_lobby_history_without_data_loss() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let old = legacy_db(&path, 9)?;
    let upgraded = Store::open(&path)?;
    assert_eq!(schema_version(&old)?, 12);
    let game = upgraded.list(Filter::default())?.remove(0);
    assert_eq!(game.rp_source, "unknown");
    assert_eq!(game.manual_locks, "");
    assert_eq!(upgraded.stats("old")?.unwrap().kills, Some(4));
    let columns = old
        .prepare("PRAGMA table_info(lobby_rp_history)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(
        columns,
        [
            "id",
            "account_name",
            "observed_at",
            "rank_tier",
            "rank_points"
        ]
    );
    assert!(dir.path().join("review.sqlite.pre-v9.bak").is_file());
    Ok(())
}

#[test]
fn v9_upgrade_preserves_legacy_rank_values_and_manual_protection() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let old = legacy_db(&path, 9)?;
    old.execute_batch(
        "UPDATE matches SET account_name='diamond-iv' WHERE id='old';
         UPDATE match_stats SET rank_tier='Diamond IV',rank_points=11310 WHERE match_id='old';
         INSERT INTO matches(id,started_at,status,map_name,mode,legend,account_name)
             VALUES('platinum',124,'complete','Olympus','ranked','Ash','platinum-i');
         INSERT INTO match_stats(match_id,rank_tier,rank_points)
             VALUES('platinum','Platinum I',10450);
         INSERT INTO matches(id,started_at,status,map_name,mode,legend,account_name,edited)
             VALUES('manual',125,'complete','Olympus','ranked','Ash','manual-account',1);
         INSERT INTO match_stats(match_id,rank_tier,rank_points,rp_delta)
             VALUES('manual','Diamond III',13120,80);",
    )?;
    let mut upgraded = Store::open(&path)?;
    assert_eq!(schema_version(&old)?, 12);
    for (id, tier, points) in [
        ("old", "Diamond IV", 11310),
        ("platinum", "Platinum I", 10450),
        ("manual", "Diamond III", 13120),
    ] {
        assert_eq!(
            upgraded
                .list(Filter::default())?
                .into_iter()
                .find(|m| m.id == id)
                .unwrap()
                .rank_table_version,
            "legacy_v1"
        );
        let stats = upgraded.stats(id)?.unwrap();
        assert_eq!(stats.rank_tier.as_deref(), Some(tier));
        assert_eq!(stats.rank_points, Some(points));
    }
    let summaries = upgraded.list_accounts()?;
    for (account, tier, points) in [
        ("diamond-iv", "Diamond IV", 11310),
        ("platinum-i", "Platinum I", 10450),
        ("manual-account", "Diamond III", 13120),
    ] {
        let summary = summaries
            .iter()
            .find(|s| s.account_name == account)
            .unwrap();
        assert_eq!(summary.latest_rank_tier.as_deref(), Some(tier));
        assert_eq!(summary.latest_rank_points, Some(points));
    }
    upgraded.update_match_details(
        "old",
        &MatchDetails {
            map_name: "World's Edge".into(),
            legend: "Ash".into(),
            placement: None,
            kills: Some(4),
            assists: None,
            knocks: None,
            damage: None,
            rank_tier: None,
            rank_points: None,
            rp_delta: None,
            account_name: "diamond-iv".into(),
        },
    )?;
    let stats = upgraded.stats("old")?.unwrap();
    assert_eq!(stats.rank_tier.as_deref(), Some("Diamond IV"));
    assert_eq!(stats.rank_points, Some(11310));
    assert_eq!(upgraded.review("manual")?.unwrap().game.rp_source, "manual");
    assert!(!upgraded.apply_lobby_differential("manual", "Diamond III", 13170, 70)?);
    let stats = upgraded.stats("manual")?.unwrap();
    assert_eq!(stats.rank_points, Some(13120));
    assert_eq!(stats.rp_delta, Some(80));
    Ok(())
}

#[test]
fn failed_migration_rolls_back_and_retry_keeps_first_backup() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let db = legacy_db(&path, 7)?;
    db.execute_batch("ALTER TABLE ring_zones ADD COLUMN source TEXT;")?;
    assert!(Store::open(&path).is_err());
    let backup = dir.path().join("review.sqlite.pre-v7.bak");
    let original = std::fs::read(&backup).unwrap();
    assert_eq!(schema_version(&db)?, 7);
    assert!(db.prepare("SELECT capture FROM matches").is_err());
    db.execute_batch("ALTER TABLE ring_zones DROP COLUMN source;")?;
    Store::open(&path)?;
    assert_eq!(schema_version(&db)?, 12);
    assert_eq!(std::fs::read(backup).unwrap(), original);
    Ok(())
}

#[test]
fn invalid_existing_backup_stops_upgrade_without_overwriting() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let db = legacy_db(&path, 8)?;
    let backup = dir.path().join("review.sqlite.pre-v8.bak");
    std::fs::write(&backup, b"keep").unwrap();
    assert!(
        Store::open(&path)
            .err()
            .unwrap()
            .to_string()
            .contains("备份失败")
    );
    assert_eq!(std::fs::read(backup).unwrap(), b"keep");
    assert_eq!(schema_version(&db)?, 8);
    Ok(())
}

#[test]
fn future_schema_explains_old_program_without_migrating() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let db = Connection::open(&path)?;
    db.execute_batch("PRAGMA user_version=42; BEGIN IMMEDIATE")?;
    let message = Store::open(&path).err().unwrap().to_string();
    assert!(message.contains("42") && message.contains("旧版程序"));
    assert!(!dir.path().join("review.sqlite.pre-v42.bak").exists());
    Ok(())
}

#[test]
fn v11_upgrade_normalizes_modes_and_preserves_rank_evidence() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.sqlite");
    let old = legacy_db(&path, 10)?;
    old.execute_batch(
        "UPDATE matches SET mode='Trios' WHERE id='old';
         INSERT INTO matches(id,started_at,status,map_name,mode,legend,account_name,capture,needs_review,review_note)
             VALUES('ranked-evidence',124,'complete','Olympus','Trios','Ash','A','live',0,NULL);
         INSERT INTO match_stats(match_id,kills,rank_tier,rank_points,rp_delta)
             VALUES('ranked-evidence',2,'Platinum II',10000,50);
         INSERT INTO matches(id,started_at,status,map_name,mode,legend,needs_review,review_note)
             VALUES('control',125,'complete','Olympus','Control','Ash',1,'排位分待核对');
         INSERT INTO match_stats(match_id,kills,rp_delta) VALUES('control',2,0);",
    )?;
    let mut upgraded = Store::open(&path)?;
    assert_eq!(schema_version(&old)?, 12);
    let games = upgraded.list(Filter::default())?;
    assert_eq!(games.iter().find(|g| g.id == "old").unwrap().mode, "pubs");
    let ranked = games.iter().find(|g| g.id == "ranked-evidence").unwrap();
    assert_eq!(ranked.mode, "pubs");
    assert!(ranked.needs_review);
    assert_eq!(
        upgraded.stats("ranked-evidence")?.unwrap().rp_delta,
        Some(50)
    );
    let control = games.iter().find(|g| g.id == "control").unwrap();
    assert_eq!(control.mode, "mixtape");
    assert!(!control.needs_review);
    assert_eq!(upgraded.stats("control")?.unwrap().rp_delta, None);
    assert!(upgraded.review("old")?.unwrap().squad_members.is_empty());
    assert!(dir.path().join("review.sqlite.pre-v10.bak").is_file());
    Ok(())
}

#[test]
fn legacy_imports_recover_only_valid_batches() -> Result<()> {
    for version in [9, 10, 11] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.sqlite");
        let db = legacy_db(&path, version)?;
        // The second ID crosses a millisecond boundary.
        for (id, start, end, path) in [
            (1700000000000999_i64, 0, 600000, "good.mp4"),
            (1700000000001000, 1200000, 1800000, "good.mp4"),
            (1700000000010000, 10, 600010, "bad.mp4"),
            (1700000000010001, 1200010, 1800010, "bad.mp4"),
        ] {
            db.execute("INSERT INTO matches(id,started_at,ended_at,video_path,capture,status,map_name,mode,legend) VALUES(?,?,?,?, 'import','complete','Olympus','pubs','Ash')",params![id.to_string(),1700000000000_i64+start,1700000000000_i64+end,path])?;
        }
        db.execute_batch("INSERT INTO combat_events(match_id,id,timestamp_ms,kind,confidence,counted) VALUES ('1700000000001000','kill',1250000,'kill',1,1),('1700000000010001','kill',50000,'kill',1,1);")?;
        let mut store = Store::open(&path)?;
        let r = store.review("1700000000001000")?.unwrap();
        assert_eq!(r.game.video_start_ms, Some(1200000));
        assert_eq!(
            r.combat_events[0].timestamp_ms,
            r.game.video_start_ms.unwrap() + 50000
        );
        for id in ["1700000000010000", "1700000000010001"] {
            assert_eq!(store.review(id)?.unwrap().game.video_start_ms, None);
        }
    }
    Ok(())
}
