mod airports;
mod terminal;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::Value;
use std::{
    error::Error,
    fs,
    io::{IsTerminal, Write},
    path::PathBuf,
    process::{Command as ProcessCommand, Stdio},
    time::Duration,
};
use url::Url;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const DISPATCH: &str = "https://dispatch.simbrief.com/options/custom";
const FETCH: &str = "https://www.simbrief.com/api/xml.fetcher.php";

#[derive(Parser)]
#[command(version, about, color = clap::ColorChoice::Never)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Prepare a flight in SimBrief and open the dispatch page.
    Create(CreateArgs),
    /// Fetch and cache a user's latest generated flight plan.
    Latest {
        /// Navigraph alias (not the login email).
        #[arg(long, required_unless_present = "pilot_id", conflicts_with = "pilot_id")]
        username: Option<String>,
        /// SimBrief Pilot ID (alternative to username).
        #[arg(long, value_parser = pilot_id)]
        pilot_id: Option<String>,
        /// Output complete JSON instead of a readable summary.
        #[arg(long)]
        json: bool,
    },
    /// Read the cached flight plan without contacting SimBrief.
    Show {
        /// Optionally select a JSON field, e.g. general.route.
        #[arg(long)]
        field: Option<String>,
    },
    /// Export the cached flight plan.
    Export {
        #[arg(long, value_enum, default_value = "json")]
        format: ExportFormat,
        /// Output path; standard output if omitted.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Enter a new plan with terminal editing and airport completion.
    Interactive {
        /// Print the dispatch link, but do not launch the browser.
        #[arg(long)]
        no_open: bool,
        /// Use standard input without raw terminal editing or Tab completion.
        #[arg(long)]
        plain: bool,
    },
    /// Search or update the offline airport index.
    Airports {
        #[command(subcommand)]
        command: AirportCommand,
    },
}

#[derive(Subcommand)]
enum AirportCommand {
    /// Search by ICAO, IATA, airport name or city.
    Search {
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Download the worldwide OurAirports database or import a local CSV.
    Update {
        #[arg(long)]
        file: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ExportFormat {
    Json,
    Text,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Units {
    Kgs,
    Lbs,
}

impl Units {
    fn as_str(self) -> &'static str {
        match self {
            Self::Kgs => "KGS",
            Self::Lbs => "LBS",
        }
    }
}

#[derive(Args, Debug)]
struct CreateArgs {
    /// Departure ICAO, IATA or airport name.
    origin: String,
    /// Arrival ICAO, IATA or airport name.
    destination: String,
    #[arg(long, default_value = "A320", value_parser = aircraft_code)]
    aircraft: String,
    #[arg(long, value_enum, default_value = "kgs")]
    units: Units,
    #[arg(long)]
    route: Option<String>,
    #[arg(long)]
    alternate: Option<String>,
    #[arg(long, value_parser = flight_level)]
    flight_level: Option<u16>,
    #[arg(long, value_parser = departure_time)]
    departure_time: Option<String>,
    #[arg(long)]
    airline: Option<String>,
    #[arg(long)]
    flight_number: Option<String>,
    #[arg(long)]
    callsign: Option<String>,
    #[arg(long)]
    passengers: Option<u16>,
    #[arg(long)]
    no_open: bool,
}

fn icao(input: &str) -> std::result::Result<String, String> {
    let code = input.trim().to_ascii_uppercase();
    if code.len() == 4 && code.bytes().all(|b| b.is_ascii_uppercase()) {
        Ok(code)
    } else {
        Err("expected a four-letter ICAO airport code".into())
    }
}

fn aircraft_code(input: &str) -> std::result::Result<String, String> {
    let code = input.trim().to_ascii_uppercase();
    if (2..=4).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Ok(code)
    } else {
        Err("expected a 2-4 character aircraft type code".into())
    }
}

fn pilot_id(input: &str) -> std::result::Result<String, String> {
    if (1..=7).contains(&input.len()) && input.bytes().all(|b| b.is_ascii_digit()) {
        Ok(input.into())
    } else {
        Err("expected a 1-7 digit SimBrief Pilot ID".into())
    }
}

fn flight_level(input: &str) -> std::result::Result<u16, String> {
    let upper = input.to_ascii_uppercase();
    upper
        .strip_prefix("FL")
        .unwrap_or(&upper)
        .parse::<u16>()
        .ok()
        .filter(|n| (1..=999).contains(n))
        .ok_or_else(|| "expected a flight level such as 340 or FL340".into())
}

fn departure_time(input: &str) -> std::result::Result<String, String> {
    let Some((hours, minutes)) = input.split_once(':') else {
        return Err("expected UTC time HH:MM".into());
    };
    if hours.len() == 2 && minutes.len() == 2
        && hours.bytes().all(|b| b.is_ascii_digit())
        && minutes.bytes().all(|b| b.is_ascii_digit())
        && hours.parse::<u8>().is_ok_and(|n| n < 24)
        && minutes.parse::<u8>().is_ok_and(|n| n < 60)
    {
        Ok(input.into())
    } else {
        Err("expected UTC time HH:MM".into())
    }
}

fn dispatch_url(args: &CreateArgs) -> Result<Url> {
    let mut url = Url::parse(DISPATCH)?;
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("orig", &args.origin)
            .append_pair("dest", &args.destination)
            .append_pair("type", &args.aircraft)
            .append_pair("units", args.units.as_str());
        for (key, value) in [
            ("route", &args.route),
            ("altn", &args.alternate),
            ("airline", &args.airline),
            ("fltnum", &args.flight_number),
            ("callsign", &args.callsign),
        ] {
            if let Some(value) = value.as_deref() {
                query.append_pair(key, value);
            }
        }
        if let Some(fl) = args.flight_level {
            query.append_pair("fl", &format!("FL{fl:03}"));
        }
        if let Some(pax) = args.passengers {
            query.append_pair("pax", &pax.to_string());
        }
        if let Some(time) = &args.departure_time {
            if let Some((hours, minutes)) = time.split_once(':') {
                query.append_pair("deph", hours).append_pair("depm", minutes);
            }
        }
    }
    Ok(url)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkAction {
    Open,
    Copy,
    Print,
}

fn link_action(input: &str) -> std::result::Result<LinkAction, String> {
    match input.trim().to_ascii_lowercase().as_str() {
        "open" | "o" => Ok(LinkAction::Open),
        "copy" | "c" => Ok(LinkAction::Copy),
        "print" | "p" => Ok(LinkAction::Print),
        _ => Err("expected open, copy or print".into()),
    }
}

fn copy_with(program: &str, args: &[&str], text: &str) -> Result<()> {
    let mut child = ProcessCommand::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Close stdin before waiting; clipboard tools read until EOF.
    let written = child.stdin.take().expect("piped stdin").write_all(text.as_bytes());
    let status = child.wait()?;
    written?;
    if !status.success() {
        return Err(format!("{program} exited with {status}").into());
    }
    Ok(())
}

fn copy_link(text: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    return copy_with("clip.exe", &[], text);

    #[cfg(target_os = "macos")]
    return copy_with("pbcopy", &[], text);

    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            && copy_with("wl-copy", &[], text).is_ok()
        {
            return Ok(());
        }
        if copy_with("xclip", &["-selection", "clipboard"], text).is_ok()
            || copy_with("xsel", &["--clipboard", "--input"], text).is_ok()
        {
            return Ok(());
        }
        Err("clipboard unavailable; install wl-clipboard (Wayland) or xclip/xsel (X11) and run in a graphical session".into())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    Err("clipboard copying is not supported on this platform".into())
}

fn output_link(url: &Url, action: LinkAction) -> Result<()> {
    // Perform the action using the URL itself, not the terminal's rendered line.
    let result: Result<()> = match action {
        LinkAction::Open => {
            eprintln!("Opening SimBrief. Sign in if needed, review the options, then generate the plan.");
            webbrowser::open(url.as_str()).map_err(Into::into)
        }
        LinkAction::Copy => copy_link(url.as_str()).map(|()| {
            eprintln!("Link copied to clipboard.");
        }),
        LinkAction::Print => Ok(()),
    };
    // Always print the clean URL, including if opening/copying failed.
    println!("{url}");
    result
}

fn create(args: CreateArgs) -> Result<()> {
    let action = if args.no_open { LinkAction::Print } else { LinkAction::Open };
    output_link(&dispatch_url(&args)?, action)
}

fn fetch_url(username: Option<&str>, pilot_id: Option<&str>) -> Result<Url> {
    let mut url = Url::parse(FETCH)?;
    {
        let mut query = url.query_pairs_mut();
        match (username, pilot_id) {
            (Some(name), None) if !name.trim().is_empty() => {
                query.append_pair("username", name.trim());
            }
            (None, Some(id)) => {
                query.append_pair("userid", id);
            }
            _ => return Err("provide a Navigraph alias or a SimBrief Pilot ID".into()),
        }
        query
            .append_pair("client", concat!("simbrief-cli-", env!("CARGO_PKG_VERSION")))
            .append_pair("json", "v2");
    }
    Ok(url)
}

fn fetch_latest(username: Option<&str>, pilot_id: Option<&str>) -> Result<Value> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;
    let response = client.get(fetch_url(username, pilot_id)?).send()?;
    let status = response.status();
    let body = response.text()?;
    if !status.is_success() {
        let message = serde_json::from_str::<Value>(&body).ok()
            .and_then(|v| scalar(v.pointer("/fetch/status")))
            .unwrap_or_else(|| "check your alias or Pilot ID and generate a plan first".into());
        return Err(format!("SimBrief returned HTTP {status}: {message}").into());
    }
    let value: Value = serde_json::from_str(&body)?;
    if value.get("origin").is_none() || value.get("destination").is_none() {
        return Err("SimBrief did not return a valid flight plan".into());
    }
    Ok(value)
}

fn cache_path() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or("could not locate the local data directory")?
        .join("simbrief-cli")
        .join("latest.json"))
}

fn save_cache(plan: &Value) -> Result<()> {
    let path = cache_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_string_pretty(plan)?)?;
    Ok(())
}

fn read_cache() -> Result<Value> {
    let path = cache_path()?;
    if !path.exists() {
        return Err("no cached plan; run simbrief latest --username YOUR_ALIAS first".into());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn scalar(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn summary(plan: &Value) -> String {
    let fields = [
        ("Origin", "/origin/icao_code"),
        ("Destination", "/destination/icao_code"),
        ("Aircraft", "/aircraft/icaocode"),
        ("Callsign", "/atc/callsign"),
        ("Departure runway", "/origin/plan_rwy"),
        ("Arrival runway", "/destination/plan_rwy"),
        ("Alternate", "/alternate/icao_code"),
        ("Route", "/general/route"),
        ("Cruise altitude (ft)", "/general/initial_altitude"),
        ("Cost index", "/general/costindex"),
        ("Weight units", "/params/units"),
        ("Block fuel", "/fuel/plan_ramp"),
        ("Trip fuel", "/fuel/enroute_burn"),
        ("Flight time (seconds)", "/times/est_time_enroute"),
        ("AIRAC cycle", "/params/airac"),
        ("OFP generated (Unix timestamp)", "/params/time_generated"),
    ];
    let mut out = String::new();
    for (label, pointer) in fields {
        if let Some(value) = scalar(plan.pointer(pointer)) {
            out.push_str(&format!("{label}: {value}\n"));
        }
    }
    if out.is_empty() {
        out.push_str("No recognized summary fields. Use export --format json.\n");
    }
    out
}

fn show_field(plan: &Value, field: &str) -> Result<()> {
    let mut current = plan;
    for part in field.split('.') {
        current = match current {
            Value::Array(values) => part.parse::<usize>().ok().and_then(|i| values.get(i)),
            _ => current.get(part),
        }
        .ok_or_else(|| format!("field not found: {field}"))?;
    }
    if let Some(value) = scalar(Some(current)) {
        println!("{value}");
    } else {
        println!("{}", serde_json::to_string_pretty(current)?);
    }
    Ok(())
}

fn resolve_create(mut args: CreateArgs, db: &airports::AirportDb) -> Result<()> {
    args.origin = db.resolve(&args.origin)?;
    args.destination = db.resolve(&args.destination)?;
    args.alternate = args.alternate.as_deref().map(|a| db.resolve(a)).transpose()?;
    create(args)
}

fn interactive(no_open: bool, plain: bool) -> Result<()> {
    let db = airports::AirportDb::load()?;
    if !airports::has_download() {
        eprintln!("Using the starter airport index. Run simbrief airports update for worldwide coverage.");
    }
    let mut terminal = terminal::Terminal::new(&db, plain)?;
    let origin = terminal.validated("Departure (ICAO, IATA or name)", None, true, |s| db.resolve(s))?;
    eprintln!("Departure: {origin}");
    let destination = terminal.validated("Arrival (ICAO, IATA or name)", None, true, |s| db.resolve(s))?;
    eprintln!("Arrival: {destination}");
    let aircraft = terminal.validated("Aircraft type", Some("A320"), false, aircraft_code)?;
    let units = terminal.validated("Weight units (kgs/lbs)", Some("kgs"), false, |s| {
        match s.to_ascii_lowercase().as_str() {
            "kgs" => Ok(Units::Kgs),
            "lbs" => Ok(Units::Lbs),
            _ => Err("expected kgs or lbs".into()),
        }
    })?;
    let route = terminal.prompt("Route (blank for SimBrief defaults)", Some(""), false)?;
    let alternate = terminal.validated("Alternate (optional)", Some(""), true, |s| {
        if s.is_empty() { Ok(None) } else { db.resolve(s).map(Some) }
    })?;
    let fl = terminal.validated("Flight level (blank for SimBrief defaults)", Some(""), false, |s| {
        if s.is_empty() { Ok(None) } else { flight_level(s).map(Some) }
    })?;
    let action = if no_open {
        LinkAction::Print
    } else if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        terminal.validated("Link action (open/copy/print)", Some("open"), false, link_action)?
    } else {
        LinkAction::Open
    };
    // Release the readline editor before launching a browser or printing the URL.
    drop(terminal);
    let args = CreateArgs {
        origin, destination, aircraft, units,
        route: if route.is_empty() { None } else { Some(route) },
        alternate,
        flight_level: fl,
        departure_time: None,
        airline: None,
        flight_number: None,
        callsign: None,
        passengers: None,
        no_open,
    };
    output_link(&dispatch_url(&args)?, action)
}

fn run() -> Result<()> {
    match Cli::parse().command {
        Command::Create(args) => resolve_create(args, &airports::AirportDb::load()?),
        Command::Latest { username, pilot_id, json } => {
            let plan = fetch_latest(username.as_deref(), pilot_id.as_deref())?;
            save_cache(&plan)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&plan)?);
            } else {
                print!("{}", summary(&plan));
            }
            Ok(())
        }
        Command::Show { field } => {
            let plan = read_cache()?;
            if let Some(field) = field {
                show_field(&plan, &field)?;
            } else {
                print!("{}", summary(&plan));
            }
            Ok(())
        }
        Command::Export { format, output } => {
            let plan = read_cache()?;
            let content = match format {
                ExportFormat::Json => serde_json::to_string_pretty(&plan)?,
                ExportFormat::Text => summary(&plan),
            };
            if let Some(path) = output {
                let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
                file.write_all(content.as_bytes())?;
                eprintln!("Saved {}", path.display());
            } else {
                println!("{}", content.trim_end());
            }
            Ok(())
        }
        Command::Interactive { no_open, plain } => interactive(no_open, plain),
        Command::Airports { command } => match command {
            AirportCommand::Update { file } => {
                airports::update(file.as_deref())?;
                Ok(())
            }
            AirportCommand::Search { query, limit } => {
                let db = airports::AirportDb::load()?;
                let matches = db.search(&query.join(" "));
                if matches.is_empty() {
                    eprintln!("No matching airports. Try simbrief airports update.");
                } else {
                    for airport in matches.iter().take(limit) {
                        println!("{}", airport.label());
                    }
                    if matches.len() > limit {
                        eprintln!("{} more matches; increase --limit to see them.", matches.len() - limit);
                    }
                }
                Ok(())
            }
        },
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Error: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_normalizes_codes() {
        assert_eq!(icao(" ulaa ").unwrap(), "ULAA");
        assert!(icao("ULA1").is_err());
        assert_eq!(aircraft_code("a320").unwrap(), "A320");
        assert!(pilot_id("12x").is_err());
        assert_eq!(flight_level("FL340").unwrap(), 340);
        assert!(departure_time("24:00").is_err());
        assert!(departure_time("08:05").is_ok());
    }

    #[test]
    fn link_actions_accept_full_names_and_shortcuts() {
        assert_eq!(link_action("open").unwrap(), LinkAction::Open);
        assert_eq!(link_action(" O ").unwrap(), LinkAction::Open);
        assert_eq!(link_action("copy").unwrap(), LinkAction::Copy);
        assert_eq!(link_action("C").unwrap(), LinkAction::Copy);
        assert_eq!(link_action("print").unwrap(), LinkAction::Print);
        assert_eq!(link_action("p").unwrap(), LinkAction::Print);
        assert!(link_action("invalid").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn copy_command_receives_exact_url_without_newline() {
        let url = "https://example.com/?orig=UUEE&dest=LTAI&altn=LTBJ";
        // The sentinel prevents shell command substitution from stripping a trailing newline.
        copy_with(
            "sh",
            &["-c", r#"test "$(cat; printf x)" = "$1"x"#, "sh", url],
            url,
        ).unwrap();
    }

    #[test]
    fn dispatch_link_has_no_terminal_padding() {
        let cli = Cli::try_parse_from([
            "simbrief", "create", "UUEE", "LTAI", "--alternate", "LTBJ", "--no-open",
        ]).unwrap();
        let Command::Create(args) = cli.command else { panic!("wrong command") };
        let url = dispatch_url(&args).unwrap();
        assert_eq!(url.as_str(), "https://dispatch.simbrief.com/options/custom?orig=UUEE&dest=LTAI&type=A320&units=KGS&altn=LTBJ");
        assert!(!url.as_str().chars().any(char::is_whitespace));
    }

    #[test]
    fn dispatch_parameters_are_encoded() {
        let cli = Cli::try_parse_from([
            "simbrief", "create", "ulaa", "uuee", "--route", "ABC & XYZ",
            "--flight-level", "340", "--departure-time", "09:05", "--no-open",
        ]).unwrap();
        let Command::Create(mut args) = cli.command else { panic!("wrong command") };
        args.origin = icao(&args.origin).unwrap();
        args.destination = icao(&args.destination).unwrap();
        let url = dispatch_url(&args).unwrap();
        let pairs = url.query_pairs().into_owned().collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(pairs["orig"], "ULAA");
        assert_eq!(pairs["dest"], "UUEE");
        assert_eq!(pairs["type"], "A320");
        assert_eq!(pairs["route"], "ABC & XYZ");
        assert_eq!(pairs["fl"], "FL340");
        assert_eq!(pairs["depm"], "05");
        assert!(!pairs.contains_key("altn"));
    }

    #[test]
    fn latest_endpoint_includes_client_and_version() {
        let url = fetch_url(Some("user&name"), None).unwrap();
        let pairs = url.query_pairs().into_owned().collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(pairs["username"], "user&name");
        assert_eq!(pairs["json"], "v2");
        assert!(pairs["client"].starts_with("simbrief-cli-"));
        assert!(fetch_url(Some(""), None).is_err());
        assert!(Cli::try_parse_from(["simbrief", "latest"]).is_err());
    }

    #[test]
    fn summary_handles_missing_and_numeric_values() {
        let plan = json!({
            "origin": {"icao_code": "ULAA"},
            "destination": {"icao_code":"UUEE"},
            "general": {"initial_altitude": 34000, "route": "ABC DEF"},
            "fuel": {"plan_ramp": "4500"},
        });
        let result = summary(&plan);
        assert!(result.contains("Origin: ULAA\n"));
        assert!(result.contains("Cruise altitude (ft): 34000\n"));
        assert!(result.contains("Block fuel: 4500\n"));
        assert!(!result.contains("Alternate:"));
    }
}
