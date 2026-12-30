use super::*;

fn joined() -> Client {
    let mut client = Client {
        pid: 42,
        ..Client::default()
    };
    let join = Msg::default()
        .put(1, "join")
        .put(2, "game")
        .put(3, "sdk")
        .num(5, 1);
    let out = client.handle(&join.0).unwrap();
    assert_eq!(out.frames.len(), 2);
    assert_eq!(out.event, None);
    client
}

fn call(client: &mut Client, id: &str, method: u32, args: Msg, expected: &str) -> Option<Event> {
    let request = Msg::default()
        .num(1, 1)
        .num(2, 1)
        .num(5, 1)
        .put(method, args);
    let generic = Msg::default()
        .num(1, 1)
        .put(2, Msg::default().put(1, request));
    let bus = Msg::default().put(1, id).put(20, generic);
    let out = client.handle(&bus.0).unwrap();
    let expected_issue = match expected {
        "CLIENT_PID_MISMATCH" => Some(Status::PidMismatch),
        "HUNT_CLIENT_REQUIRED" | "SDK_INSTANCE_REQUIRED" => Some(Status::Rejected),
        "GROUP_NOT_FOUND" => Some(Status::MissingGroup),
        "HIGHLIGHT_NOT_CONFIGURED" => Some(Status::MissingType),
        _ => None,
    };
    assert_eq!(out.issue, expected_issue);
    assert_eq!(out.frames.len(), 1);
    let reply = Fields::parse(&out.frames[0].0).unwrap();
    assert_eq!(reply.text(10).unwrap(), id);
    assert_eq!(reply.text(6).unwrap(), "game");
    assert_eq!(reply.text(7).unwrap(), "sdk");
    let mut response = reply;
    for tag in [20, 2, 2] {
        response = Fields::parse(response.get(tag).unwrap()).unwrap();
    }
    assert_eq!(response.text(2).unwrap(), expected);
    assert_eq!(response.num(1), Some(u64::from(expected != "SUCCESS")));
    out.event
}

fn open(names: &[&str]) -> Client {
    let mut client = joined();
    let create = Msg::default().num(2, 42).put(3, r"C:\Games\HuntGame.exe");
    assert_eq!(call(&mut client, "create", 19, create, "SUCCESS"), None);
    assert_eq!(client.status, Status::Connected);
    let mut config = Msg::default();
    for name in names {
        config = config.put(3, Msg::default().put(1, name));
    }
    assert_eq!(call(&mut client, "configure", 16, config, "SUCCESS"), None);
    let group = Msg::default().put(1, "round");
    assert_eq!(call(&mut client, "open", 11, group, "SUCCESS"), None);
    client
}

fn highlight(name: &str) -> Msg {
    Msg::default().put(2, "round").put(3, name)
}

#[test]
fn opaque_ids_deduplicate_retries_only_within_one_connection() {
    let mut c = open(&[KILL, DOWN]);
    assert_eq!(c.status, Status::InGroup);
    for (id, name, expected) in [
        ("k", KILL, Some(Event::Kill)),
        ("k\0", KILL, Some(Event::Kill)),
        ("d", DOWN, Some(Event::Death)),
        ("k", KILL, None),
    ] {
        assert_eq!(call(&mut c, id, 14, highlight(name), "SUCCESS"), expected);
    }
    assert_eq!(c.status, Status::Live);
    let mut next = open(&[KILL, DOWN]);
    assert_eq!(
        call(&mut next, "k", 14, highlight(KILL), "SUCCESS"),
        Some(Event::Kill)
    );
}

#[test]
fn create_requires_both_the_pipe_pid_and_hunt() {
    for (pid, game, error) in [
        (43, "HuntGame.exe", "CLIENT_PID_MISMATCH"),
        (42, "OtherHuntGame.exe", "HUNT_CLIENT_REQUIRED"),
    ] {
        let mut c = joined();
        let args = Msg::default().num(2, pid).put(3, game);
        assert_eq!(call(&mut c, "create", 19, args, error), None);
        assert_eq!(c.status, Status::Joined);
        assert_eq!(
            call(&mut c, "k", 14, highlight(KILL), "SDK_INSTANCE_REQUIRED"),
            None
        );
    }
}

#[test]
fn only_configured_combat_in_an_open_group_counts() {
    let mut c = open(&[KILL, "ASSIST"]);
    assert_eq!(c.status, Status::Partial);
    assert_eq!(call(&mut c, "a", 14, highlight("ASSIST"), "SUCCESS"), None);
    assert_eq!(
        call(&mut c, "d", 14, highlight(DOWN), "HIGHLIGHT_NOT_CONFIGURED"),
        None
    );
    assert_eq!(
        call(&mut c, "k", 14, highlight(KILL), "SUCCESS"),
        Some(Event::Kill)
    );
    assert_eq!(c.status, Status::Partial);
    let group = Msg::default().put(1, "round");
    assert_eq!(call(&mut c, "close", 12, group, "SUCCESS"), None);
    assert_eq!(
        call(&mut c, "late", 14, highlight(KILL), "GROUP_NOT_FOUND"),
        None
    );
}

#[test]
fn setup_order_and_summary_do_not_count_as_combat() {
    let mut c = joined();
    assert_eq!(c.status, Status::Joined);
    let create = Msg::default().num(2, 42).put(1, "").put(4, "Hunt1896");
    assert_eq!(call(&mut c, "create", 19, create, "SUCCESS"), None);
    let group = Msg::default().put(1, "round");
    assert_eq!(call(&mut c, "open", 11, group, "SUCCESS"), None);
    assert_eq!(c.status, Status::Connected);
    let config = Msg::default()
        .put(3, Msg::default().put(1, KILL))
        .put(3, Msg::default().put(1, DOWN));
    assert_eq!(call(&mut c, "configure", 16, config, "SUCCESS"), None);
    assert_eq!(c.status, Status::InGroup);
    assert_eq!(call(&mut c, "summary", 17, Msg::default(), "SUCCESS"), None);
    assert_eq!(
        call(&mut c, "down", 14, highlight(DOWN), "SUCCESS"),
        Some(Event::Death)
    );
    assert_eq!(c.status, Status::Live);
    assert_eq!(
        call(
            &mut c,
            "close",
            12,
            Msg::default().put(1, "round"),
            "SUCCESS"
        ),
        None
    );
    assert_eq!(c.status, Status::Ready);
    assert_eq!(call(&mut c, "destroy", 20, Msg::default(), "SUCCESS"), None);
    assert_eq!(c.status, Status::Waiting);
    assert_eq!(
        call(
            &mut c,
            "after",
            14,
            highlight(KILL),
            "SDK_INSTANCE_REQUIRED"
        ),
        None
    );
}

#[test]
fn ignores_ack_and_rejects_encrypted_frames() {
    let mut c = joined();
    let ack = Msg::default()
        .put(10, "join")
        .put(21, Msg::default().num(1, 2));
    let out = c.handle(&ack.0).unwrap();
    assert!(out.frames.is_empty());
    assert_eq!(out.event, None);
    for tag in [22, 200] {
        let frame = Msg::default().put(tag, [1, 2, 3]);
        assert!(
            matches!(c.handle(&frame.0), Err(e) if e.kind() == std::io::ErrorKind::Unsupported)
        );
    }
}
