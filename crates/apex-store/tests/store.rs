use apex_store::*;
fn sample(id: &str, map: &str) -> Review {
    Review {
        game: Match {
            id: id.into(),
            map_name: map.into(),
            legend: "Ash".into(),
            mode: "ranked".into(),
            status: "complete".into(),
            ..Default::default()
        },
        stats: Some(Stats {
            kills: Some(3),
            rp_delta: Some(-5),
            rank_tier: Some("铂金 II".into()),
            rank_points: Some(12450),
            ..Default::default()
        }),
        combat_events: ["combat", "death", "drop"]
            .map(|kind| CombatEvent {
                id: kind.into(),
                kind: kind.into(),
                map_x: Some(1.),
                map_y: Some(2.),
                confidence: 0.9,
                counted: true,
                ..Default::default()
            })
            .into(),
        track_points: vec![TrackPoint {
            timestamp_ms: 20,
            map_x: 3.,
            ..Default::default()
        }],
        ring_zones: vec![RingZone {
            round: 1,
            radius: 20.,
            kind: "next".into(),
            ..Default::default()
        }],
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
        Some("白金 II"),
        Some(12450),
        Some(128),
    )?);
    assert_eq!(
        db.stats("summary-first")?,
        Some(Stats {
            kills: Some(2),
            assists: Some(1),
            damage: Some(664),
            rank_tier: Some("白金 II".into()),
            rank_points: Some(12450),
            rp_delta: Some(128),
            ..Default::default()
        })
    );
    assert!(db.update_match_ranked_stats("summary-first", None, None, Some(-16))?);
    assert_eq!(db.stats("summary-first")?.unwrap().rank_points, Some(12450));
    assert!(!db.update_match_ranked_stats("summary-first", None, None, Some(-16))?);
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
