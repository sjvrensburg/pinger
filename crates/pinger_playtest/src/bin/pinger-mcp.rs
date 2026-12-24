//! `pinger-mcp`: an MCP server (stdio) through which an LLM plays PINGER
//! (P6-09, ADR 0008). Each session is a `pinger --agent stdio` child
//! process on the fair channel; see `pinger_playtest::mcp` and
//! `docs/agent/mcp.md`.
//!
//! stdout carries the MCP protocol only; everything else goes to stderr.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use pinger_agent_protocol::bytes;
use pinger_playtest::SectorKind;
use pinger_playtest::mcp::params::{
    ActArgs, EndSessionArgs, HoldArgs, NoteArgs, ObserveArgs, PingAndListenArgs, StartSessionArgs,
    StepArgs, TurnToArgs, WaitUntilArgs,
};
use pinger_playtest::mcp::tools::{McpConfig, McpServer, ToolOutput, spawn_process};
use pinger_playtest::tunables::{Axis, file_reader, variants};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};

const USAGE: &str = "\
pinger-mcp: an MCP server (stdio) for LLM agents to play PINGER (P6-09)

USAGE:
  pinger-mcp [OPTIONS]

OPTIONS:
  --game PATH          the game binary (default: $PINGER_GAME, else pinger next to this executable)
  --out DIR            session folders: game log and replay (default out/mcp-sessions)
  --asset-root DIR     the folder holding assets/ (default: $BEVY_ASSET_ROOT, else the current
                       folder if it has assets/)
  --tunables DIR       every game reads its tunables from DIR
  --set KEY=VALUE      a tunable override for every session (repeatable), as pinger-playtest
                       --tunables with one value: speed=60, fauna.listener.hearing.threshold_db=*0.8
  --tuning DIR         the shipped tunables --set starts from (default <asset root>/assets/tuning)
  --sector test|generated
                       the dive's sector (default test; generated: sector 0 of the session's seed)
  --seed N             the seed of a start_session without one (default 0)
  --pin-seed           every session gets --seed, whatever seed it asks for
  --wave-threads N     CPU wave solver threads per game
  --max-sessions N     sessions open at once (default 4)
  --image-scale N      the scope image is scaled up N times (default 4)
  --text-only          never attach an image, for a model that takes none
  -h, --help           this text

Configure it in Claude Code with a .mcp.json at the repository root (docs/agent/mcp.md).
";

/// What the `guide` tool answers: the player guide (the briefing and
/// controls a human tester gets, and how the tools map to them).
const GUIDE: &str = include_str!("../../../../docs/agent/llm-player-guide.md");

/// The server's MCP instructions. Clients cut long ones (Claude Code after
/// about 4000 characters, which is half the guide), so they only say where
/// the guide is.
const INSTRUCTIONS: &str = "PINGER, a sonar game you play through these tools. \
Before your first session call `guide`: the player guide, with what the moderator says to a playtester, \
the controls card, how time passes, and what each line of the screen's text stands for.";

#[derive(Debug, Default)]
struct Args {
    cfg: McpConfig,
    sets: Vec<String>,
    tuning: Option<PathBuf>,
}

fn default_game() -> PathBuf {
    if let Some(p) = std::env::var_os("PINGER_GAME") {
        return PathBuf::from(p);
    }
    let name = format!("pinger{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

fn default_asset_root() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BEVY_ASSET_ROOT") {
        return Some(PathBuf::from(p));
    }
    let cwd = std::env::current_dir().ok()?;
    cwd.join("assets").is_dir().then_some(cwd)
}

fn parse_args(argv: &[String]) -> Result<Option<Args>, String> {
    let mut a = Args {
        cfg: McpConfig {
            game: default_game(),
            asset_root: default_asset_root(),
            ..McpConfig::default()
        },
        ..Args::default()
    };
    let mut it = argv.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        let number = |v: String| {
            v.parse::<u64>()
                .map_err(|_| format!("{flag}: `{v}` is not a whole number"))
        };
        match flag.as_str() {
            "-h" | "--help" => return Ok(None),
            "--game" => a.cfg.game = PathBuf::from(value()?),
            "--out" => a.cfg.out = PathBuf::from(value()?),
            "--asset-root" => a.cfg.asset_root = Some(PathBuf::from(value()?)),
            "--tunables" => a.cfg.tunables_dir = Some(PathBuf::from(value()?)),
            "--set" => a.sets.push(value()?),
            "--text-only" => a.cfg.text_only = true,
            "--pin-seed" => a.cfg.pin_seed = true,
            "--tuning" => a.tuning = Some(PathBuf::from(value()?)),
            "--sector" => a.cfg.sector = SectorKind::parse(&value()?)?,
            "--seed" => a.cfg.default_seed = number(value()?)?,
            "--wave-threads" => {
                a.cfg.wave_threads = Some(
                    u32::try_from(number(value()?)?)
                        .map_err(|_| "--wave-threads: too large".to_string())?,
                );
            }
            "--max-sessions" => {
                a.cfg.max_sessions = usize::try_from(number(value()?)?)
                    .map_err(|_| "--max-sessions: too large".to_string())?
                    .max(1);
            }
            "--image-scale" => {
                a.cfg.image_scale = u32::try_from(number(value()?)?)
                    .map_err(|_| "--image-scale: too large".to_string())?
                    .clamp(1, 8);
            }
            other => return Err(format!("unknown option `{other}` (see --help)")),
        }
    }
    Ok(Some(a))
}

/// The `--set` overrides, from the shipped tunables in `tuning`.
fn overrides(sets: &[String], tuning: &Path) -> Result<BTreeMap<String, String>, String> {
    if sets.is_empty() {
        return Ok(BTreeMap::new());
    }
    let axes = sets
        .iter()
        .map(|s| Axis::parse(s))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(a) = axes.iter().find(|a| a.values.len() != 1) {
        return Err(format!("--set {}: give exactly one value", a.name));
    }
    let mut vars = variants(&axes, &file_reader(tuning))?;
    match vars.pop() {
        Some(v) if vars.is_empty() => Ok(v.overrides),
        _ => Err("--set: the overrides do not make one variant".into()),
    }
}

/// The MCP handler: the tools, each run on the blocking pool.
#[derive(Clone)]
struct PingerMcp {
    server: Arc<McpServer>,
    tool_router: ToolRouter<Self>,
}

fn to_result(out: ToolOutput) -> CallToolResult {
    let mut content = vec![ContentBlock::text(out.text)];
    if let Some((png, caption)) = out.image {
        content.push(ContentBlock::image(bytes::encode(&png), "image/png"));
        content.push(ContentBlock::text(format!("(image: {caption})")));
    }
    if out.is_error {
        CallToolResult::error(content)
    } else {
        CallToolResult::success(content)
    }
}

async fn run<A: Send + 'static>(
    server: Arc<McpServer>,
    args: A,
    tool: fn(&McpServer, A) -> ToolOutput,
) -> CallToolResult {
    match tokio::task::spawn_blocking(move || tool(&server, args)).await {
        Ok(out) => to_result(out),
        Err(e) => to_result(ToolOutput::error(format!("the tool failed: {e}"))),
    }
}

#[tool_router]
impl PingerMcp {
    fn new(server: McpServer) -> Self {
        Self {
            server: Arc::new(server),
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "The player guide: what the moderator says, the controls card, how time passes and what each \
        line of the screen's text stands for. Read it before the first session."
    )]
    async fn guide(&self) -> CallToolResult {
        to_result(ToolOutput::text(GUIDE))
    }

    #[tool(
        description = "Start a new game in its own process and return its first screen (the title). \
        Returns a session id (s1, ...) that the other tools take; with one session open they need none. \
        Arguments: seed (optional), backend cpu (default) or gpu, image (attach the scope image to every result)."
    )]
    async fn start_session(
        &self,
        Parameters(args): Parameters<StartSessionArgs>,
    ) -> CallToolResult {
        run(self.server.clone(), args, McpServer::start_session).await
    }

    #[tool(
        description = "Look at the screen again; time does not pass. image: attach the scope image; \
        grid: add the scope drawn as a character grid."
    )]
    async fn observe(&self, Parameters(args): Parameters<ObserveArgs>) -> CallToolResult {
        run(self.server.clone(), args, McpServer::observe).await
    }

    #[tool(
        description = "Move levers and fire one-shot actions (pilot), or use the menus (ui). Only the levers \
        you name change; actions fire on the next tick. Time does not pass: follow with step, hold, \
        wait_until or ping_and_listen."
    )]
    async fn act(&self, Parameters(args): Parameters<ActArgs>) -> CallToolResult {
        run(self.server.clone(), args, McpServer::act).await
    }

    #[tool(
        description = "Let time pass: ticks fixed ticks (60 per game second, up to 18000) with the levers as \
        they are, then look at the screen."
    )]
    async fn step(&self, Parameters(args): Parameters<StepArgs>) -> CallToolResult {
        run(self.server.clone(), args, McpServer::step).await
    }

    #[tool(
        description = "Set levers (cmd, as in act; actions fire at once) and let seconds pass, then look. \
        Stops early when something happens: a new sound, a warning, a hit, the arm's result or a screen change. The levers stay set."
    )]
    async fn hold(&self, Parameters(args): Parameters<HoldArgs>) -> CallToolResult {
        run(self.server.clone(), args, McpServer::hold).await
    }

    #[tool(
        description = "Keep the levers and let time pass until one of events happens (or max_seconds), then look. \
        A new sound, a warning, a hit, the arm's result or a screen change always stops it."
    )]
    async fn wait_until(&self, Parameters(args): Parameters<WaitUntilArgs>) -> CallToolResult {
        run(self.server.clone(), args, McpServer::wait_until).await
    }

    #[tool(
        description = "Ping (tick or sweep; aim a sweep with aim_deg from the heading or bearing_deg on the compass), then listen for seconds with the levers \
        as they are, then look. Stops early when something happens."
    )]
    async fn ping_and_listen(
        &self,
        Parameters(args): Parameters<PingAndListenArgs>,
    ) -> CallToolResult {
        run(self.server.clone(), args, McpServer::ping_and_listen).await
    }

    #[tool(
        description = "Turn to a compass heading the short way, then let go of the yaw lever and look. The other \
        levers stay. max_yaw (default 1) limits the lever, max_seconds (default 20) the time. A hit, a warning, the \
        arm's result or a screen change stops it; a new sound does not."
    )]
    async fn turn_to(&self, Parameters(args): Parameters<TurnToArgs>) -> CallToolResult {
        run(self.server.clone(), args, McpServer::turn_to).await
    }

    #[tool(
        description = "Think aloud: store a short note (what you notice, think or intend) in the session's \
        replay at the current tick."
    )]
    async fn note(&self, Parameters(args): Parameters<NoteArgs>) -> CallToolResult {
        run(self.server.clone(), args, McpServer::note).await
    }

    #[tool(
        description = "End the session and its game. save_replay (default true) keeps the replay and returns its path."
    )]
    async fn end_session(&self, Parameters(args): Parameters<EndSessionArgs>) -> CallToolResult {
        run(self.server.clone(), args, McpServer::end_session).await
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for PingerMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("pinger-mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

async fn serve(server: McpServer) -> Result<(), String> {
    let handler = PingerMcp::new(server);
    let state = handler.server.clone();
    let service = handler
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| format!("MCP start-up failed: {e}"))?;
    let ended = service.waiting().await;
    // Close every game cleanly so each writes its replay.
    let reports = tokio::task::spawn_blocking(move || state.shutdown())
        .await
        .unwrap_or_default();
    for r in reports {
        eprintln!("pinger-mcp: {r}");
    }
    ended.map(|_| ()).map_err(|e| format!("MCP service: {e}"))
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&argv) {
        Ok(Some(a)) => a,
        Ok(None) => {
            eprint!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("pinger-mcp: {e}");
            return ExitCode::from(2);
        }
    };
    let mut cfg = args.cfg;
    let tuning = args.tuning.clone().unwrap_or_else(|| {
        cfg.asset_root
            .clone()
            .unwrap_or_default()
            .join("assets")
            .join("tuning")
    });
    cfg.overrides = match overrides(&args.sets, &tuning) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("pinger-mcp: {e}");
            return ExitCode::from(2);
        }
    };
    if !cfg.game.exists() {
        eprintln!(
            "pinger-mcp: warning: the game binary {} does not exist yet (cargo build --release -p pinger)",
            cfg.game.display()
        );
    }
    eprintln!(
        "pinger-mcp: game {}, sessions in {}, sector {}",
        cfg.game.display(),
        cfg.out.display(),
        cfg.sector.name()
    );
    let server = McpServer::new(cfg, Box::new(spawn_process));
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("pinger-mcp: no async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(serve(server)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pinger-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn arguments() {
        let a = parse_args(&argv(
            "--game /x/pinger --out o --seed 7 --sector generated --max-sessions 0 --image-scale 99 \
             --wave-threads 2 --set speed=60",
        ))
        .expect("parse")
        .expect("not help");
        assert_eq!(a.cfg.game, PathBuf::from("/x/pinger"));
        assert_eq!(a.cfg.out, PathBuf::from("o"));
        assert_eq!(a.cfg.default_seed, 7);
        assert_eq!(a.cfg.sector, SectorKind::Generated);
        assert_eq!(a.cfg.max_sessions, 1);
        assert_eq!(a.cfg.image_scale, 8);
        assert_eq!(a.cfg.wave_threads, Some(2));
        assert_eq!(a.sets, vec!["speed=60".to_string()]);
        assert!(parse_args(&argv("--help")).expect("ok").is_none());
        assert!(parse_args(&argv("--seed x")).is_err());
        assert!(parse_args(&argv("--seed")).is_err());
        assert!(parse_args(&argv("--oracle")).is_err(), "no such option");
        assert!(parse_args(&argv("--sector deep")).is_err());
    }

    #[test]
    fn set_overrides_the_shipped_tunables() {
        let tuning = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning");
        let o = overrides(&["speed=60".to_string()], &tuning).expect("override");
        let wave = o.get("wave").expect("wave.ron overridden");
        assert!(wave.contains("60"), "{wave}");
        assert!(overrides(&[], &tuning).expect("none").is_empty());
        assert!(overrides(&["speed=60,90".to_string()], &tuning).is_err());
    }

    #[test]
    fn the_instructions_lead_to_the_player_guide() {
        assert!(INSTRUCTIONS.contains("call `guide`"));
        assert!(INSTRUCTIONS.len() < 1000, "clients cut long instructions");
        assert!(GUIDE.contains("choose NEW CAMPAIGN"));
        assert!(!GUIDE.to_lowercase().contains("oracle"));
    }

    #[test]
    fn every_tool_is_listed() {
        let names: Vec<String> = PingerMcp::tool_router()
            .list_all()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        for want in [
            "guide",
            "start_session",
            "observe",
            "act",
            "step",
            "hold",
            "wait_until",
            "ping_and_listen",
            "turn_to",
            "note",
            "end_session",
        ] {
            assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
        }
        assert_eq!(names.len(), 11, "{names:?}");
    }
}
