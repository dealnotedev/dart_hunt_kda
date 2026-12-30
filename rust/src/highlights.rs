//! Local, metadata-only endpoint for the plaintext Highlights SDK v1 protocol.
//! Field numbers follow BusMessage.proto and sdk.proto. No capture or file API.
mod pipe;
#[cfg(test)]
mod tests;
mod wire;

use crate::game_log::Event;
use std::{
    collections::VecDeque,
    io::{ErrorKind::InvalidData, Result},
};
use windows_sys::{Win32::System::Com::CoCreateGuid, core::GUID};
use wire::{Fields, Msg};

pub use pipe::listen;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Waiting,
    Busy,
    Unavailable,
    Joined,
    Connected,
    Partial,
    Ready,
    InGroup,
    Live,
    Unsupported,
    Encrypted,
    PidMismatch,
    Rejected,
    Incompatible,
    MissingType,
    MissingGroup,
}

impl Status {
    fn initializing(self) -> bool {
        matches!(self, Self::Waiting | Self::Joined)
    }

    fn diagnostic(self) -> bool {
        matches!(
            self,
            Self::PidMismatch
                | Self::Rejected
                | Self::Incompatible
                | Self::MissingType
                | Self::MissingGroup
                | Self::Unsupported
                | Self::Encrypted
        )
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    State(Status),
    Combat(Event),
}

const KILL: &str = "HUNTER_KILLED";
const DOWN: &str = "PLAYER_DOWNED";

fn envelope(system: &str, module: &str) -> Result<Msg> {
    let mut guid = GUID::default();
    // SAFETY: the output pointer is valid for the entire call.
    if unsafe { CoCreateGuid(&mut guid) } < 0 {
        return Err(std::io::Error::other("Cannot allocate a message ID"));
    }
    let [a, b, c, d, e, f, g, h] = guid.data4;
    let id = format!(
        "{:08x}-{:04x}-{:04x}-{a:02x}{b:02x}-{c:02x}{d:02x}{e:02x}{f:02x}{g:02x}{h:02x}",
        guid.data1, guid.data2, guid.data3
    );
    Ok(Msg::default().put(1, id).put(2, system).put(3, module))
}

fn permissions(mut msg: Msg, field: u32, scopes: Vec<u64>) -> Msg {
    for scope in scopes {
        let allowed = (1..=7).contains(&scope);
        msg = msg.put(field, Msg::default().num(1, scope).num(2, allowed.into()));
    }
    msg
}

// Filter by the SDK's process name, game title, client name or process path.
// These values are self-reported. Only the pipe PID comes from Windows.
fn is_hunt(create: &Fields<'_>) -> bool {
    [3, 4, 1, 7]
        .iter()
        .filter_map(|&n| create.text(n).ok())
        .any(|name| {
            let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
            matches!(
                base.to_ascii_lowercase().as_str(),
                "huntgame.exe"
                    | "hunt.exe"
                    | "huntgame"
                    | "hunt"
                    | "huntshowdown"
                    | "huntshowdown1896"
                    | "hunt1896"
                    | "hunt: showdown 1896"
                    | "hunt showdown 1896"
                    | "hunt: showdown"
                    | "hunt showdown"
            )
        })
}

#[derive(Default)]
struct Client {
    pid: u32,
    system: String,
    module: String,
    status: Status,
    definitions: Vec<String>,
    groups: Vec<String>,
    // Deduplicate recent retries by request ID. Time, group and highlight
    // type can all be identical on two different legitimate kills.
    seen: VecDeque<String>,
}

#[derive(Default)]
struct Output {
    frames: Vec<Msg>,
    event: Option<Event>,
    issue: Option<Status>,
}

impl Client {
    fn handle(&mut self, bytes: &[u8]) -> Result<Output> {
        let bus = Fields::parse(bytes)?;
        if bus.get(22).is_some() || bus.get(200).is_some() {
            return Err(std::io::ErrorKind::Unsupported.into());
        }
        let mut out = Output::default();
        let join = bus.num(5) == Some(1);
        let request = if join {
            self.system = bus.text(2)?.to_owned();
            self.module = bus.text(3)?.to_owned();
            if self.status == Status::Waiting {
                self.status = Status::Joined;
            }
            None
        } else {
            let Some(generic) = bus.get(20) else {
                return Ok(out);
            };
            let generic = Fields::parse(generic)?;
            let sdk = Fields::parse(generic.get(2).unwrap_or_default())?;
            let Some(request) = sdk.get(1) else {
                return Ok(out);
            };
            if self.system.is_empty() {
                return Err(InvalidData.into());
            }
            Some(Fields::parse(request)?)
        };
        // IDs are opaque. In particular, do not trim trailing NULs.
        let id = bus.text(1)?;
        let route = |field, fallback: &str| match bus.get(field) {
            None | Some([]) => Ok(fallback.to_owned()),
            _ => bus.text(field).map(str::to_owned),
        };
        let system = route(2, &self.system)?;
        let module = route(3, &self.module)?;
        let reply = |from, name| -> Result<Msg> {
            Ok(envelope(from, name)?
                .put(6, &system)
                .put(7, &module)
                .put(10, id)
                .put(21, Msg::default().num(1, 2))) // Completed
        };
        if let Some(request) = request {
            let mut notice = None;
            let response = self
                .request(&request, id, &mut out, &mut notice)
                .unwrap_or_else(|_| {
                    out.issue = Some(Status::Unsupported);
                    Msg::default().num(1, 1).put(2, "INVALID_REQUEST")
                });
            let mut send = |kind: u32, body: Msg| -> Result<()> {
                let generic = Msg::default()
                    .num(1, kind.into())
                    .put(2, Msg::default().put(kind, body));
                out.frames.push(reply("NvNode", "SDKAPI")?.put(20, generic));
                Ok(())
            };
            send(2, response)?;
            if let Some(notice) = notice {
                send(3, notice)?;
            }
        } else {
            let peer = Msg::default().put(1, "NvNode").put(2, "SDKAPI");
            out.frames
                .push(reply("MessageBusBroadcast", "Broadcaster")?.put(15, peer));
            out.frames.push(envelope("NvNode", "SDKAPI")?.num(5, 1));
        }
        Ok(out)
    }

    fn request(
        &mut self,
        req: &Fields<'_>,
        id: &str,
        out: &mut Output,
        notice: &mut Option<Msg>,
    ) -> Result<Msg> {
        let mut fail = |issue, error: &str| {
            out.issue = issue;
            Ok(Msg::default().num(1, 1).put(2, error))
        };
        if req.num(1) != Some(1) {
            return fail(Some(Status::Incompatible), "UNSUPPORTED_IPC_VERSION");
        }
        let component = req.num(5).ok_or(InvalidData)?;
        let mut calls = (10..=25).filter_map(|n| req.get(n).map(|data| (n, data)));
        let (method, data) = calls.next().ok_or(InvalidData)?;
        if calls.next().is_some() || req.num(2).is_none() {
            return Err(InvalidData.into());
        }
        if self.status.initializing() && !matches!(method, 10 | 19 | 21) {
            return fail(Some(Status::Rejected), "SDK_INSTANCE_REQUIRED");
        }
        let arg = Fields::parse(data)?;
        let ok = Msg::default().num(1, 0).put(2, "SUCCESS");
        match method {
            19 => {
                // CreateSDKInstance
                if arg.num(2) != Some(self.pid.into()) {
                    return fail(Some(Status::PidMismatch), "CLIENT_PID_MISMATCH");
                }
                // Process and game names are optional in the SDK. The PID
                // must still match the Windows pipe client in either case.
                if !is_hunt(&arg) && !pipe::hunt_executable(self.pid) {
                    return fail(Some(Status::Rejected), "HUNT_CLIENT_REQUIRED");
                }
                let mut scopes = arg.scopes(6)?;
                if scopes.is_empty() {
                    scopes.extend(1..=7);
                }
                if self.status.initializing() {
                    self.status = Status::Connected;
                }
                // Compatibility version expected by the legacy client.
                let version = Msg::default().put(1, "3.28.0.412").num(2, 1).num(3, 0);
                Ok(ok.put(11, permissions(version, 4, scopes)))
            }
            24 => {
                // RequestPermission + PermissionsChanged
                let scopes = permissions(Msg::default(), 1, arg.scopes(1)?);
                *notice = Some(Msg::default().num(1, component).put(10, scopes));
                Ok(ok)
            }
            16 => {
                // ConfigureHighlights
                let mut names = Vec::new();
                for def in arg.all(3) {
                    let name = Fields::parse(def)?.text(1)?;
                    if names.len() >= 256 || name.len() > 128 {
                        return Err(InvalidData.into());
                    }
                    names.push(name.to_owned());
                }
                self.definitions = names;
                self.refresh_status();
                Ok(ok)
            }
            11 => {
                let group = arg.text(1)?;
                if !self.groups.iter().any(|g| g == group) {
                    if self.groups.len() >= 128 {
                        return fail(Some(Status::Unsupported), "TOO_MANY_GROUPS");
                    }
                    self.groups.push(group.to_owned());
                    if self.status == Status::Ready {
                        self.status = Status::InGroup;
                    }
                }
                Ok(ok)
            }
            12 => {
                let group = arg.text(1)?;
                self.groups.retain(|g| g != group);
                if self.groups.is_empty() && matches!(self.status, Status::Live | Status::InGroup) {
                    self.refresh_status();
                }
                Ok(ok)
            }
            14 => {
                // SetVideoHighlight. Accept metadata immediately, without post-roll.
                let group = arg.text(2)?;
                let name = arg.text(3)?;
                if self.seen.iter().any(|old| old == id) {
                    return Ok(ok);
                }
                if !self.groups.iter().any(|g| g == group) {
                    return fail(Some(Status::MissingGroup), "GROUP_NOT_FOUND");
                }
                if !self.configured(name) {
                    return fail(Some(Status::MissingType), "HIGHLIGHT_NOT_CONFIGURED");
                }
                out.event = Some(match name {
                    KILL => Event::Kill,
                    DOWN => Event::Death,
                    _ => return Ok(ok),
                });
                if self.seen.len() == 4096 {
                    self.seen.pop_front();
                }
                self.seen.push_back(id.to_owned());
                if self.status == Status::InGroup {
                    self.status = Status::Live;
                }
                Ok(ok)
            }
            23 => {
                let mut config = Msg::default().num(1, 1);
                for name in &self.definitions {
                    let enabled = matches!(name.as_str(), KILL | DOWN);
                    config = config.put(2, Msg::default().put(1, name).num(2, enabled.into()));
                }
                Ok(ok.put(14, config))
            }
            10 => Ok(ok.put(10, Msg::default().put(1, "en-US"))),
            17 => Ok(ok), // Acknowledge summary requests. There are no saved clips.
            21 => Ok(ok.put(12, Msg::default().num(1, 1))),
            22 => Ok(ok.put(13, Msg::default().num(1, 0))), // No clips in any group.
            20 => {
                self.status = Status::Waiting;
                self.groups.clear();
                self.definitions.clear();
                Ok(ok)
            }
            _ => fail(None, "NOT_SUPPORTED"),
        }
    }

    fn configured(&self, name: &str) -> bool {
        self.definitions.iter().any(|def| def == name)
    }

    fn refresh_status(&mut self) {
        self.status = if !self.configured(KILL) || !self.configured(DOWN) {
            Status::Partial
        } else if self.groups.is_empty() {
            Status::Ready
        } else {
            Status::InGroup
        };
    }
}
