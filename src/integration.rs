//! End-to-end protocol checks on localhost. No external credentials or network.
use crate::{
    feed,
    qb::Qb,
    store::{Endpoint, Feed},
    torrent,
};
use std::{thread, time::Duration};
use tiny_http::{Header, Response, Server};

const PAYLOAD: &str =
    "d4:infod6:lengthi1e4:name3:foo12:piece lengthi16384e6:pieces20:00000000000000000000ee";

fn start() -> (Server, String) {
    let s = Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", s.server_addr());
    (s, base)
}

#[test]
fn subscription_to_nas_with_pause_resume_and_duplicate_check() {
    let (server, addr) = start();
    let hash = torrent::hashes(PAYLOAD.as_bytes()).unwrap().remove(0);
    let origin = addr.clone();
    let mock = thread::spawn(move || {
        for (step, expected) in [
            "rss?key=private",
            "download/1",
            "auth/login",
            "app/version",
            "app/defaultSavePath",
            "sync/maindata",
            "torrents/info",
            "torrents/add",
            "torrents/info",
            "torrents/info",
            "torrents/stop",
            "torrents/info",
            "torrents/start",
            "torrents/info",
        ]
        .iter()
        .enumerate()
        {
            let mut req = server
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .expect("missing request");
            let url = req.url().to_owned();
            if step < 2 {
                assert_eq!(url, format!("/{expected}"))
            } else {
                assert_eq!(
                    url.split('?').next().unwrap(),
                    format!("/api/v2/{expected}")
                );
                let header = |name: &'static str| {
                    req.headers()
                        .iter()
                        .find(|h| h.field.equiv(name))
                        .map(|h| h.value.as_str())
                };
                assert_eq!(header("Origin"), Some(origin.as_str()));
                if step > 2 {
                    assert_eq!(header("Cookie"), Some("QBT_SID_1234=session"))
                }
            }
            let mut body = vec![];
            req.as_reader().read_to_end(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            let reply=match step {
                0=>r#"<rss version="2.0"><channel><item><title>Example movie 2160p</title><guid>1</guid><enclosure url="/download/1" type="application/x-bittorrent" length="1024"/></item></channel></rss>"#.into(),
                1=>PAYLOAD.into(),
                2=>{assert_eq!(body,"username=admin&password=a%26b");"Ok.".into()}
                3=>"v5.1.1".into(),
                4=>"/media".into(),
                5=>r#"{"torrents":{},"server_state":{"free_space_on_disk":1048576,"global_ratio":"2.35"}}"#.into(),
                6=>"[]".into(),
                7=>{
                    for marker in [PAYLOAD,"name=\"torrents\"","name=\"tags\"","name=\"category\"","name=\"savepath\"","/media/doc","video","Tag"]{
                        assert!(body.contains(marker),"missing {marker}")
                    }
                    assert!(!body.contains("private"));
                    "Ok.".into()
                }
                10|12=>{assert_eq!(body,format!("hashes={hash}"));String::new()}
                _=>{
                    let state=if step==11{"stoppedDL"}else{"downloading"};
                    format!(r#"[{{"name":"foo","hash":"{hash}","state":"{state}","progress":0.3}}]"#)
                }
            };
            let mut response = Response::from_string(reply);
            if step == 2 {
                response.add_header(
                    Header::from_bytes("Set-Cookie", "QBT_SID_1234=session; HttpOnly; Path=/")
                        .unwrap(),
                )
            }
            req.respond(response).unwrap();
        }
    });
    let items = feed::load(&Feed {
        label: "test".into(),
        url: format!("{addr}/rss?key=private"),
        ..Default::default()
    })
    .unwrap();
    let bytes = feed::fetch(items[0].url.as_ref().unwrap(), 1024).unwrap();
    let (client, list) = Qb::connect(&Endpoint {
        base: addr,
        user: "admin".into(),
        pass: "a&b".into(),
        ..Default::default()
    })
    .unwrap();
    assert!(list.tasks.is_empty());
    assert_eq!(list.stats.free(), Some(1048576));
    let (list, _, created) = client
        .add(
            bytes.clone(),
            "/media/doc".into(),
            "video".into(),
            "Tag".into(),
        )
        .unwrap();
    assert!(created);
    assert!(
        !client
            .add(bytes, String::new(), String::new(), String::new())
            .unwrap()
            .2
    );
    let list = client.change(&list[0]).unwrap();
    assert!(list[0].stopped());
    assert!(!client.change(&list[0]).unwrap()[0].stopped());
    mock.join().unwrap();
}

#[test]
fn a_200_login_failure_does_not_trigger_more_requests() {
    let (s, base) = start();
    let mock = thread::spawn(move || {
        let req = s.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        req.respond(Response::from_string("Fails.")).unwrap()
    });
    let err = Qb::connect(&Endpoint {
        base,
        user: "admin".into(),
        pass: "secret".into(),
        ..Default::default()
    })
    .err()
    .unwrap();
    assert!(err.to_string().contains("登录失败"));
    mock.join().unwrap();
}

#[test]
fn sensitive_addresses_are_not_exposed_in_error_messages() {
    let (s, base) = start();
    let mock = thread::spawn(move || {
        let req = s.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        req.respond(Response::from_string("NO").with_status_code(403))
            .unwrap()
    });
    let err = feed::fetch(&format!("{base}/rss?key=PRIVATE"), 100)
        .unwrap_err()
        .to_string();
    assert!(err.contains("403") && !err.contains("PRIVATE"));
    mock.join().unwrap();
}

#[test]
fn sync_handles_missing_map_numeric_ratio_and_legacy_task_fallback() {
    let (s, base) = start();
    let mock = thread::spawn(move || {
        for (method, body) in [
            ("app/version", "v4.6.0"),
            ("app/defaultSavePath", "/media"),
            (
                "sync/maindata",
                r#"{"full_update":true,"server_state":{"global_ratio":1.25,"free_space_on_disk":42}}"#,
            ),
            ("torrents/info", "[]"),
            (
                "sync/maindata",
                r#"{"torrents":{"abc":{"added_on":1},"def":{"added_on":2}},"server_state":{"free_space_on_disk":-1}}"#,
            ),
            ("sync/maindata", "not supported"),
            ("torrents/info", r#"[{"hash":"def","state":"pausedDL"}]"#),
            ("torrents/resume", ""),
            ("torrents/info", r#"[{"hash":"def","state":"downloading"}]"#),
        ] {
            let req = s.recv_timeout(Duration::from_secs(3)).unwrap().unwrap();
            assert_eq!(
                req.url().split('?').next().unwrap(),
                format!("/api/v2/{method}")
            );
            let status = if body == "not supported" { 404 } else { 200 };
            req.respond(Response::from_string(body).with_status_code(status))
                .unwrap();
        }
    });
    let (client, snap) = Qb::connect(&Endpoint {
        base,
        ..Default::default()
    })
    .unwrap();
    assert!(snap.tasks.is_empty());
    assert_eq!(snap.stats.global_ratio.as_deref(), Some("1.25"));
    assert_eq!(snap.stats.free(), Some(42));
    let second = client.snapshot().unwrap();
    assert_eq!(second.tasks[0].hash, "def");
    assert_eq!(second.stats.free(), None);
    let fallback = client.snapshot().unwrap();
    assert!(fallback.tasks[0].stopped());
    assert!(client.change(&fallback.tasks[0]).unwrap()[0].running());
    mock.join().unwrap();
}
