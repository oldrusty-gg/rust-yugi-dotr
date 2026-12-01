//! The launcher's Tournaments page and Profile badge against a real hub on
//! loopback: an account-only connection reads the tournament list (with
//! the signed-in player's badges and entry) and a bracket, read-only,
//! signed in or not. A request the hub does not take on that connection is
//! answered by nothing before the Ping's Pong.

use platform_net::config::OnlineConfig;
use platform_net::profile::{game_requests, run, Job, Paths};
use roses_server::accounts::{Accounts, PasswordCost};
use roses_server::hub::{Hub, HubAcceptor, HubData, HubSettings};
use roses_server::tournament::Tournament;
use serde_json::{json, Map};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Friday 4 Dec 2026 19:00 UTC.
const START: i64 = 1_796_410_800;

fn clock() -> i64 {
    START - 3 * 86_400
}

fn paths(data: &std::path::Path) -> Paths {
    let hello = json!({ "compat": roses_net::Compat::current("") }).as_object().unwrap().clone();
    Paths::for_data_root(data).greeting("roses-launcher test", hello)
}

#[test]
fn the_launcher_reads_the_tournaments_and_its_badges_on_an_account_connection() {
    let root = std::env::temp_dir().join(format!("roses-launcher-tourn-{:016x}", roses_server::random_u64()));
    std::fs::create_dir_all(&root).unwrap();
    let db = root.join("accounts.db");
    // A weekly tournament with two players signed up, and badges for Yugi.
    let weekly = {
        let mut a = Accounts::open(&db).unwrap();
        let mut t = Tournament::new("Weekly Tournament", None, START, 128, true, clock());
        t.id = a.insert_tournament(&t).unwrap();
        t.sign_up("Yugi", clock()).unwrap();
        t.sign_up("Joey", clock()).unwrap();
        a.save_tournament(&t).unwrap();
        a.award_badge("Yugi", 900, false).unwrap();
        a.award_badge("Yugi", 901, true).unwrap();
        a.award_badge("Yugi", 902, true).unwrap();
        t.id
    };
    let listener = roses_net::transport::LoopbackListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let server = std::thread::spawn(move || {
        let settings = HubSettings {
            name: "Roses".into(),
            password_cost: PasswordCost::TEST,
            open_signup: true,
            wall_clock: clock,
            weekly: None,
            ..HubSettings::default()
        };
        let mut hub = Hub::new(settings, HubData::synthetic(false), Accounts::open(&db).unwrap(), |l| eprintln!("hub: {l}"));
        let mut acceptors: Vec<Box<dyn HubAcceptor + Send>> = vec![Box::new(listener)];
        hub.run(&mut acceptors, &flag).unwrap();
    });
    let data = root.join("roses-data");
    std::fs::create_dir_all(&data).unwrap();
    let config = OnlineConfig { server: addr.to_string(), name: None, tls: false, pin: None };
    std::fs::write(root.join("online.json"), serde_json::to_vec(&config).unwrap()).unwrap();
    let p = paths(&data);

    // Signed out: the list for everyone (no badges, no entry).
    let list = json!({"type": "list_tournaments"});
    let out = game_requests(&p, Map::new(), &[list.clone()]).unwrap();
    assert_eq!(out.signed_in, None);
    let event = &out.answers[0][0];
    assert_eq!(event["type"], "tournaments", "{event}");
    assert!(event.get("titles").is_none(), "{event}");
    let ids: Vec<u64> = event["tournaments"].as_array().unwrap().iter().map(|t| t["id"].as_u64().unwrap()).collect();
    assert!(ids.contains(&weekly), "{event}");

    // Sign up as Yugi on the Profile page: the saved session is used.
    run(&p, Job::SignUp { username: "Yugi".into(), password: "password1".into(), invite: String::new() }).unwrap();
    let bracket = json!({"type": "tournament_bracket", "id": weekly});
    let join = json!({"type": "join_tournament", "id": weekly});
    let out = game_requests(&p, Map::new(), &[list, bracket, join, json!({"type": "tournament_bracket", "id": 4242})]).unwrap();
    assert_eq!(out.signed_in.as_deref(), Some("Yugi"));
    let event = &out.answers[0][0];
    assert_eq!((event["titles"].as_u64(), event["quick_titles"].as_u64()), (Some(1), Some(2)), "{event}");
    let mine = event["tournaments"].as_array().unwrap().iter().find(|t| t["id"] == weekly).unwrap();
    assert_eq!(mine["you"], "signed_up");
    assert_eq!(mine["entrants"], 2);
    // The preview bracket: sign-up order, with byes.
    let b = &out.answers[1][0];
    assert_eq!(b["type"], "tournament_bracket", "{b}");
    assert_eq!(b["bracket"]["preview"], true);
    assert_eq!(b["bracket"]["rounds"][0][0]["sides"][0]["name"], "Yugi");
    // Read-only: joining is not taken on this connection (no answer at all).
    assert!(out.answers[2].is_empty(), "{:?}", out.answers[2]);
    // An unknown tournament: a problem.
    assert_eq!(out.answers[3][0]["type"], "problem", "{:?}", out.answers[3]);

    stop.store(true, Ordering::Relaxed);
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}
