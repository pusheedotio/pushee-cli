//! The command tree (clap derive). Command, flag and argument names are the
//! same as in the 1.x CLI.

use std::time::Duration;

use clap::{Args, Parser, Subcommand};

use crate::output::{parse_format, Format};
use crate::util::parse_duration;

fn dur(s: &str) -> Result<Duration, String> {
    parse_duration(s)
}

#[derive(Parser, Debug)]
#[command(
    name = "pushee",
    about = "Command-line tool for Pushee push notifications",
    version,
    disable_help_subcommand = false,
    subcommand_required = true,
    arg_required_else_help = true,
    propagate_version = false,
    after_help = "Run 'pushee <command> --help' for more about a command."
)]
pub struct Cli {
    #[command(flatten)]
    pub global: Global,
    #[command(subcommand)]
    pub command: Cmd,
}

/// Flags every command accepts.
#[derive(Args, Debug, Clone)]
pub struct Global {
    /// context to use (default: the current context, or $PUSHEE_CONTEXT)
    #[arg(long, global = true, value_name = "name")]
    pub context: Option<String>,
    /// project REST key sk_... to use instead of the stored one (or $PUSHEE_API_KEY)
    #[arg(long = "api-key", global = true, value_name = "key")]
    pub api_key: Option<String>,
    /// output format: table, json or yaml
    #[arg(short = 'o', long, global = true, value_name = "format", default_value = "table", value_parser = parse_format)]
    pub output: Format,
    /// JSON output and machine-readable errors on stderr (implies --non-interactive)
    #[arg(long, global = true)]
    pub json: bool,
    /// never prompt or open a browser; refuse destructive actions without --yes (also $PUSHEE_NON_INTERACTIVE)
    #[arg(long = "non-interactive", global = true)]
    pub non_interactive: bool,
    /// disable colors (also $NO_COLOR)
    #[arg(long = "no-color", global = true)]
    pub no_color: bool,
    /// print only results, no hints or progress
    #[arg(short, long, global = true)]
    pub quiet: bool,
    /// timeout of each HTTP request
    #[arg(long, global = true, value_name = "duration", default_value = "30s", value_parser = dur)]
    pub timeout: Duration,
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Log in through the browser (device authorization)
    #[command(
        long_about = "Log in to Pushee. The CLI shows a code and opens the\nbrowser; you approve the code in the dashboard and the CLI receives a\npersonal token, stored in the OS keychain (or a 0600 file). The token is\nlisted in the dashboard under Profile > Devices, where it can be revoked.",
        after_help = "Examples:\n  pushee login\n  pushee login --context work\n  pushee login --no-browser"
    )]
    Login {
        /// do not open the browser, only print the URL
        #[arg(long = "no-browser")]
        no_browser: bool,
    },
    /// Revoke the CLI token and forget the credentials of the context
    Logout,
    /// Show who and which project the current credentials belong to
    Whoami,
    /// Call any REST endpoint (escape hatch for endpoints without a command)
    #[command(
        long_about = "Call any endpoint of the REST API (below /api/v1) with the project REST key\n(or the personal CLI token with --personal) and print the answer. Exit codes\nfollow the HTTP status like every other command.",
        after_help = "Examples:\n  pushee api GET /notifications --query limit=5\n  pushee api POST /notifications --data @payload.json\n  echo '{\"events\": []}' | pushee api POST /events --data -\n  pushee api GET /cli/projects --personal"
    )]
    Api {
        /// HTTP method: GET, POST, PUT, PATCH or DELETE
        method: String,
        /// path below /api/v1, e.g. /notifications/01J...
        path: String,
        /// request body: inline JSON, @file (JSON or YAML) or - for stdin
        #[arg(short = 'd', long, value_name = "json|@file|-")]
        data: Option<String>,
        /// query parameter key=value (repeatable)
        #[arg(long = "query", value_name = "key=value")]
        query: Vec<String>,
        /// extra header "Name: value" (repeatable)
        #[arg(short = 'H', long = "header", value_name = "name: value")]
        header: Vec<String>,
        /// authenticate with the personal CLI token instead of the REST key
        #[arg(long)]
        personal: bool,
    },
    /// List the project's apps and check their push credentials
    #[command(
        alias = "app",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    Apps {
        #[command(subcommand)]
        cmd: AppsCmd,
    },
    /// Print the shell completion script
    #[command(
        long_about = "Print a completion script for your shell. The script asks pushee itself\nfor candidates, so it always matches the installed version.",
        after_help = "Examples:\n  source <(pushee completion bash)          # bash, add to ~/.bashrc\n  source <(pushee completion zsh)           # zsh, add to ~/.zshrc\n  pushee completion fish | source           # fish, or save to ~/.config/fish/completions/pushee.fish\n  pushee completion powershell | Out-String | Invoke-Expression"
    )]
    Completion {
        /// bash, zsh, fish or powershell
        #[arg(value_name = "bash|zsh|fish|powershell")]
        shell: String,
    },
    /// Manage named contexts (account and project)
    #[command(
        long_about = "A context is a named set of: logged-in account and selected project.\nUse several contexts for several accounts or projects.",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    Context {
        #[command(subcommand)]
        cmd: ContextCmd,
    },
    /// Check the connection, credentials and app push credentials
    #[command(
        long_about = "Runs a checklist: Pushee reachable, TLS, clock skew, which credentials\nare configured, whether they are accepted, and the push credential status\nof every app. Exits with 1 when a check failed."
    )]
    Doctor,
    /// List, inspect and cancel emails
    #[command(
        alias = "email",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    Emails {
        #[command(subcommand)]
        cmd: EmailsCmd,
    },
    /// Follow user erasures
    #[command(
        alias = "erasure",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    Erasures {
        #[command(subcommand)]
        cmd: ErasuresCmd,
    },
    /// Report custom events from your side
    #[command(subcommand_required = true, arg_required_else_help = true)]
    Events {
        #[command(subcommand)]
        cmd: EventsCmd,
    },
    /// Import devices from OneSignal and follow imports
    #[command(
        alias = "import",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    Imports {
        #[command(subcommand)]
        cmd: ImportsCmd,
    },
    /// Read journeys and enroll or exit devices
    #[command(
        alias = "journey",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    Journeys {
        #[command(subcommand)]
        cmd: JourneysCmd,
    },
    /// Inspect iOS Live Activities
    #[command(
        name = "live-activities",
        alias = "live-activity",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    LiveActivities {
        #[command(subcommand)]
        cmd: LiveActivitiesCmd,
    },
    /// Connect AI agents to Pushee (MCP server configuration)
    #[command(subcommand_required = true, arg_required_else_help = true)]
    Mcp {
        #[command(subcommand)]
        cmd: McpCmd,
    },
    /// List, inspect, cancel and watch notifications
    #[command(aliases = ["notification", "n"], subcommand_required = true, arg_required_else_help = true)]
    Notifications {
        #[command(subcommand)]
        cmd: NotificationsCmd,
    },
    /// List your projects and select the one to work with
    #[command(subcommand_required = true, arg_required_else_help = true)]
    Projects {
        #[command(subcommand)]
        cmd: ProjectsCmd,
    },
    /// Manage saved segments
    #[command(
        alias = "segment",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    Segments {
        #[command(subcommand)]
        cmd: SegmentsCmd,
    },
    /// Send a push notification
    #[command(
        long_about = "Send a push notification to exactly one audience: --all, --segment,\n--external-ids, --subscriber-ids or --filters-file. Content and audience can\ncome from flags or from a JSON/YAML file with the body of\nPOST /api/v1/notifications (--file); flags override the file.",
        after_help = "Examples:\n  pushee send --title \"Hello\" --body \"World\" --all\n  pushee send --title \"Your order shipped\" --external-ids user-42,user-43 --data order_id=1042\n  pushee send --file payload.yaml --idempotency-key order-1042 --watch\n  pushee send --title \"Flash sale\" --segment 01JC6Z8Q9W3V4X5Y6Z7A8B9C0D --at 2026-12-24T09:00:00+01:00\n  pushee send --title \"Good morning\" --all --local-time 09:30\n  pushee send --template 01JC... --all --localized-title de=\"Hallo\" --localized-body de=\"Guten Tag\"\n  pushee send --segment 01JC... --title x --dry-run"
    )]
    Send(Box<SendArgs>),
    /// Inspect and cancel SMS sends
    #[command(subcommand_required = true, arg_required_else_help = true)]
    Sms {
        #[command(subcommand)]
        cmd: SmsCmd,
    },
    /// List, inspect, tag and delete subscribers (devices)
    #[command(aliases = ["subscriber", "devices"], subcommand_required = true, arg_required_else_help = true)]
    Subscribers {
        #[command(subcommand)]
        cmd: SubscribersCmd,
    },
    /// Manage notification templates
    #[command(
        alias = "template",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    Templates {
        #[command(subcommand)]
        cmd: TemplatesCmd,
    },
    /// Send a test notification to one device and follow it
    #[command(
        name = "test-push",
        long_about = "Sends a notification to exactly one subscriber id and watches it until it\nis sent or failed (exit code 9). Find the id in the dashboard, with\n`pushee subscribers list` or `pushee subscribers lookup <external-id>`.",
        after_help = "Examples:\n  pushee test-push --device 01JC6Z8Q9W3V4X5Y6Z7A8B9C0D"
    )]
    TestPush {
        /// subscriber id of the device (required)
        #[arg(long)]
        device: Option<String>,
        /// title
        #[arg(long, default_value = "Test from the Pushee CLI")]
        title: String,
        /// body
        #[arg(long, default_value = "If you can read this, push works.")]
        body: String,
        /// do not wait for the result
        #[arg(long = "no-watch")]
        no_watch: bool,
        /// poll interval
        #[arg(long, default_value = "2s", value_parser = dur, value_name = "duration")]
        interval: Duration,
    },
    /// Update the CLI to the latest release
    #[command(
        long_about = "Checks the GitHub releases of pusheedotio/pushee-cli for a newer CLI (tags\nv<version>), downloads the archive for this platform, verifies its\nSHA-256 checksum and replaces the running executable. Installed with\nHomebrew? Run `brew upgrade pushee` instead."
    )]
    Update {
        /// only report whether an update is available
        #[arg(long)]
        check: bool,
        /// install even when not newer
        #[arg(long)]
        force: bool,
    },
    /// Users (everything under one external id): read, aliases, export, erase
    #[command(
        alias = "user",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    Users {
        #[command(subcommand)]
        cmd: UsersCmd,
    },
    /// Print the CLI version
    Version,
    /// Manage webhook endpoints and listen to events locally
    #[command(
        alias = "webhook",
        subcommand_required = true,
        arg_required_else_help = true
    )]
    Webhooks {
        #[command(subcommand)]
        cmd: WebhooksCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum AppsCmd {
    /// List apps with their credential status
    List,
    /// Push credentials of the apps
    #[command(subcommand_required = true, arg_required_else_help = true)]
    Credentials {
        #[command(subcommand)]
        cmd: CredentialsCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum CredentialsCmd {
    /// Verify the APNs / FCM credentials with the providers
    #[command(
        long_about = "Asks the server to verify each app's credentials against APNs / FCM. Exits with 1 when an app has no or rejected credentials."
    )]
    Check {
        /// check only this app id
        #[arg(long, value_name = "id")]
        app: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ContextCmd {
    /// List contexts
    List,
    /// Print the current context
    Current,
    /// Make a context the current one
    Use { name: String },
    /// Create a context (log in to it with `pushee login --context <name>`)
    #[command(
        after_help = "Examples:\n  pushee context create work --use\n  pushee context create selfhosted --host https://push.example.com"
    )]
    Create {
        name: String,
        /// make it the current context
        #[arg(long = "use")]
        use_it: bool,
        /// Pushee host of a self-hosted installation (default https://pushee.io)
        #[arg(long, value_name = "url")]
        host: Option<String>,
    },
    /// Delete a context and its stored credentials (run `pushee logout` first to revoke the token)
    Delete {
        name: String,
        /// do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
}

/// Paging flags.
#[derive(Args, Debug)]
pub struct Page {
    /// page size, 1 to 100
    #[arg(long, default_value_t = 0, hide_default_value = true)]
    pub limit: i64,
    /// next_cursor of the previous page
    #[arg(long, value_name = "cursor")]
    pub cursor: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum EmailsCmd {
    /// List emails, newest first
    List {
        #[command(flatten)]
        page: Page,
        /// only this status
        #[arg(long)]
        status: Option<String>,
        /// campaign or transactional
        #[arg(long)]
        kind: Option<String>,
    },
    /// Show an email with its counts
    Get { id: String },
    /// Cancel an email that has not finished
    Cancel {
        id: String,
        /// do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum ErasuresCmd {
    /// Show an erasure
    Get { id: String },
}

#[derive(Subcommand, Debug)]
pub enum EventsCmd {
    /// Record one custom event for a subscriber or a user
    #[command(
        after_help = "Examples:\n  pushee events track purchase --external-id user-42 --value 49.9 --properties '{\"sku\": \"PRO-12\"}'"
    )]
    Track {
        name: String,
        /// the device the event belongs to
        #[arg(long = "subscriber-id", value_name = "id")]
        subscriber_id: Option<String>,
        /// your user id (counts for each of the user's devices)
        #[arg(long = "external-id", value_name = "id")]
        external_id: Option<String>,
        /// flat JSON object of properties, e.g. '{"plan": "pro"}'
        #[arg(long, value_name = "json")]
        properties: Option<String>,
        /// a number, e.g. the amount of a purchase
        #[arg(long, value_name = "number")]
        value: Option<String>,
        /// id of the notification the user opened the app from
        #[arg(long, value_name = "id")]
        notification: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ImportsCmd {
    /// Upload a OneSignal CSV export (with push tokens) and follow the import
    #[command(
        long_about = "Uploads a OneSignal \"export users\" CSV that contains the push token column\n(identifier) into one app of the project, then shows the progress until the\nimport has completed. Exits with code 9 when the import failed.",
        after_help = "Examples:\n  pushee imports onesignal export.csv --platform ios --app-identifier com.acme.app"
    )]
    Onesignal {
        #[arg(value_name = "file.csv")]
        file: String,
        /// ios or android (required)
        #[arg(long)]
        platform: Option<String>,
        /// bundle id / package name of the target app (required)
        #[arg(long = "app-identifier", value_name = "id")]
        app_identifier: Option<String>,
        /// only upload; do not wait for the import to finish
        #[arg(long = "no-wait")]
        no_wait: bool,
        /// poll interval
        #[arg(long, default_value = "2s", value_parser = dur, value_name = "duration")]
        interval: Duration,
    },
    /// Show an import
    Get { id: String },
    /// Follow an import until it has completed or failed
    Watch {
        id: String,
        /// poll interval
        #[arg(long, default_value = "2s", value_parser = dur, value_name = "duration")]
        interval: Duration,
    },
    /// Print the error report (CSV) of an import
    Errors {
        id: String,
        /// write the CSV to this file instead of stdout
        #[arg(long, value_name = "file")]
        out: Option<String>,
    },
}

/// Who a journey command is about.
#[derive(Args, Debug)]
pub struct JourneyTarget {
    /// one device
    #[arg(long = "subscriber-id", value_name = "id")]
    pub subscriber_id: Option<String>,
    /// every device of this user
    #[arg(long = "external-id", value_name = "id")]
    pub external_id: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum JourneysCmd {
    /// List journeys, newest first
    List {
        #[command(flatten)]
        page: Page,
        /// draft, active, paused or archived
        #[arg(long)]
        status: Option<String>,
    },
    /// Show a journey with its live definition
    Get { id: String },
    /// Show a journey's enrollment and message numbers
    Stats { id: String },
    /// Put a device (or every device of a user) into an active journey
    Enroll {
        id: String,
        #[command(flatten)]
        target: JourneyTarget,
    },
    /// Take a device (or every device of a user) out of a journey
    Exit {
        id: String,
        #[command(flatten)]
        target: JourneyTarget,
    },
}

#[derive(Subcommand, Debug)]
pub enum LiveActivitiesCmd {
    /// Show an activity and its latest pushes
    Get { id: String },
    /// Show one Live Activity push and its results
    #[command(name = "get-update")]
    GetUpdate { id: String },
}

#[derive(Subcommand, Debug)]
pub enum McpCmd {
    /// Print ready-to-paste MCP client configuration (Claude Code, Claude Desktop, Cursor)
    #[command(
        long_about = "Prints the configuration that connects an AI agent to the Pushee MCP server\n(<host>/mcp) of the current context, authenticated with a project REST key\n(sk_...) as a Bearer token. By default the snippets reference the key through\nthe PUSHEE_API_KEY environment variable; --with-key writes the stored key in.",
        after_help = "Examples:\n  pushee mcp config\n  pushee mcp config --client cursor --with-key\n  pushee mcp config --client claude-code --json"
    )]
    Config {
        /// only this client: claude-code, claude-desktop or cursor
        #[arg(long, value_name = "client")]
        client: Option<String>,
        /// write the REST key of the context into the snippets (keep the output private)
        #[arg(long = "with-key")]
        with_key: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum NotificationsCmd {
    /// List notifications, newest first
    List {
        #[command(flatten)]
        page: Page,
        /// only this status: queued, scheduled, sending, sent, failed or cancelled
        #[arg(long)]
        status: Option<String>,
    },
    /// Show a notification and its counts
    Get { id: String },
    /// Cancel a queued, scheduled or sending notification
    Cancel {
        id: String,
        /// do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
    /// Follow a notification's progress until it is sent, failed or cancelled
    #[command(
        long_about = "Polls the notification and shows its counts live. Exits with code 9 when it ends failed."
    )]
    Watch {
        id: String,
        /// poll interval
        #[arg(long, default_value = "2s", value_parser = dur, value_name = "duration")]
        interval: Duration,
        /// give up after this long (0: no limit)
        #[arg(long = "max-wait", default_value = "0", value_parser = dur, value_name = "duration", hide_default_value = true)]
        max_wait: Duration,
    },
}

#[derive(Subcommand, Debug)]
pub enum ProjectsCmd {
    /// List the projects your account can see (needs `pushee login`)
    List,
    /// Select a project: mints a REST key for this CLI login and stores it
    #[command(
        long_about = "Select the project the REST commands work with. The CLI mints a project\nREST key bound to your CLI login (revoked with it) and stores it in the\nkeychain. Only organization owners and admins may mint keys; others pass a\nREST key with --api-key or PUSHEE_API_KEY instead."
    )]
    Use {
        #[arg(value_name = "id|name")]
        project: String,
    },
}

/// Fields of a segment write.
#[derive(Args, Debug)]
pub struct SegmentFields {
    /// JSON/YAML file with {"name", "definition"}
    #[arg(long, value_name = "file")]
    pub file: Option<String>,
    /// segment name
    #[arg(long)]
    pub name: Option<String>,
    /// JSON/YAML file with the definition {"match", "rules"}
    #[arg(long = "definition-file", value_name = "file")]
    pub definition_file: Option<String>,
}

#[derive(Subcommand, Debug)]
pub enum SegmentsCmd {
    /// List segments by name
    List,
    /// Show a segment with its current estimated count
    Get { id: String },
    /// Create a segment
    #[command(
        after_help = "Examples:\n  pushee segments create --name \"Pro users\" --definition-file pro.yaml"
    )]
    Create {
        #[command(flatten)]
        fields: SegmentFields,
    },
    /// Change a segment's name and/or definition
    Update {
        id: String,
        #[command(flatten)]
        fields: SegmentFields,
    },
    /// Delete a segment
    Delete {
        id: String,
        /// do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Args, Debug, Default)]
pub struct SendArgs {
    /// JSON or YAML file with the request body (- for stdin)
    #[arg(long, value_name = "file")]
    pub file: Option<String>,
    /// title (1 to 200 characters, merge tags allowed)
    #[arg(long)]
    pub title: Option<String>,
    /// body text
    #[arg(long)]
    pub body: Option<String>,
    /// https image URL
    #[arg(long = "image-url", value_name = "url")]
    pub image_url: Option<String>,
    /// collapse id: a newer push with the same id replaces this one
    #[arg(long = "collapse-id", value_name = "id")]
    pub collapse_id: Option<String>,
    /// iOS thread id (grouping)
    #[arg(long = "thread-id", value_name = "id")]
    pub thread_id: Option<String>,
    /// Android notification channel id
    #[arg(long = "android-channel-id", value_name = "id")]
    pub android_channel_id: Option<String>,
    /// passive, active or time-sensitive
    #[arg(long = "ios-interruption-level", value_name = "level")]
    pub ios_interruption_level: Option<String>,
    /// custom data key=value (repeatable)
    #[arg(long, value_name = "key=value")]
    pub data: Vec<String>,
    /// action button id=title (repeatable, at most 3)
    #[arg(long, value_name = "id=title")]
    pub action: Vec<String>,
    /// title for a language, lang=text (repeatable), e.g. de=Hallo
    #[arg(long = "localized-title", value_name = "lang=text")]
    pub localized_title: Vec<String>,
    /// body for a language, lang=text (repeatable)
    #[arg(long = "localized-body", value_name = "lang=text")]
    pub localized_body: Vec<String>,
    /// template id: content fields not given come from the template
    #[arg(long, value_name = "id")]
    pub template: Option<String>,
    /// send to every active subscriber
    #[arg(long)]
    pub all: bool,
    /// saved segment id
    #[arg(long, value_name = "id")]
    pub segment: Option<String>,
    /// external ids (comma separated or repeated)
    #[arg(long = "external-ids", value_name = "ids")]
    pub external_ids: Vec<String>,
    /// subscriber ids (comma separated or repeated)
    #[arg(long = "subscriber-ids", value_name = "ids")]
    pub subscriber_ids: Vec<String>,
    /// JSON/YAML file with an ad-hoc audience {"match", "rules"}
    #[arg(long = "filters-file", value_name = "file")]
    pub filters_file: Option<String>,
    /// send at this instant: RFC 3339 with offset (2026-12-24T09:00:00Z) or +duration (+2h)
    #[arg(long, value_name = "time")]
    pub at: Option<String>,
    /// send at this wall-clock time HH:MM in each subscriber's timezone
    #[arg(long = "local-time", value_name = "HH:MM")]
    pub local_time: Option<String>,
    /// with --local-time: the date YYYY-MM-DD
    #[arg(long = "local-date", value_name = "date")]
    pub local_date: Option<String>,
    /// at most this many deliveries a minute (0: no throttle)
    #[arg(long = "throttle-per-minute", value_name = "n")]
    pub throttle_per_minute: Option<i64>,
    /// do not apply the project's frequency cap (transactional)
    #[arg(long = "ignore-frequency-cap")]
    pub ignore_frequency_cap: bool,
    /// Idempotency-Key header: retries with the same key never send twice
    #[arg(long = "idempotency-key", value_name = "key")]
    pub idempotency_key: Option<String>,
    /// only estimate the audience, send nothing
    #[arg(long = "dry-run")]
    pub dry_run: bool,
    /// follow the progress until the notification is sent or failed
    #[arg(long)]
    pub watch: bool,
    /// poll interval for --watch
    #[arg(long, default_value = "2s", value_parser = dur, value_name = "duration")]
    pub interval: Duration,
}

#[derive(Subcommand, Debug)]
pub enum SmsCmd {
    /// Show an SMS send with its counts
    Get { id: String },
    /// List the messages of an SMS send
    Messages {
        id: String,
        /// only messages with this status
        #[arg(long)]
        status: Option<String>,
        /// next_cursor of the previous page
        #[arg(long, value_name = "cursor")]
        cursor: Option<String>,
    },
    /// Cancel an SMS send that has not finished
    Cancel {
        id: String,
        /// do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum SubscribersCmd {
    /// List subscribers, newest first
    #[command(
        after_help = "Examples:\n  pushee subscribers list --platform ios --tag plan:pro --limit 50"
    )]
    List {
        #[command(flatten)]
        page: Page,
        /// only this external id
        #[arg(long = "external-id", value_name = "id")]
        external_id: Option<String>,
        /// ios, android or web
        #[arg(long)]
        platform: Option<String>,
        /// active or inactive
        #[arg(long)]
        status: Option<String>,
        /// only subscribers with this tag, key:value
        #[arg(long, value_name = "key:value")]
        tag: Option<String>,
        /// true or false
        #[arg(long = "identity-verified", value_name = "bool")]
        identity_verified: Option<String>,
    },
    /// Show a subscriber
    Get { id: String },
    /// Set or remove tags of a subscriber
    #[command(
        after_help = "Examples:\n  pushee subscribers tag 01JC... --set plan=pro --set seats=25 --remove beta"
    )]
    Tag {
        id: String,
        /// tag key=value to set (repeatable)
        #[arg(long, value_name = "key=value")]
        set: Vec<String>,
        /// tag key to remove (repeatable)
        #[arg(long, value_name = "key")]
        remove: Vec<String>,
    },
    /// Set (or with --clear remove) the external id of a subscriber
    #[command(name = "set-external-id")]
    SetExternalId {
        id: String,
        #[arg(value_name = "external-id")]
        external_id: Option<String>,
        /// remove the external id
        #[arg(long)]
        clear: bool,
    },
    /// Delete a subscriber for good
    Delete {
        id: String,
        /// do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
    /// Find the subscribers of external ids
    Lookup {
        #[arg(value_name = "external-id", required = true, num_args = 1..)]
        external_ids: Vec<String>,
        /// only devices whose external id is verified
        #[arg(long = "verified-only")]
        verified_only: bool,
    },
}

/// Fields of a template write.
#[derive(Args, Debug)]
pub struct TemplateFields {
    /// JSON/YAML file with the template fields
    #[arg(long, value_name = "file")]
    pub file: Option<String>,
    /// template name
    #[arg(long)]
    pub name: Option<String>,
    /// title
    #[arg(long)]
    pub title: Option<String>,
    /// body
    #[arg(long)]
    pub body: Option<String>,
    /// image URL
    #[arg(long = "image-url", value_name = "url")]
    pub image_url: Option<String>,
    /// custom data key=value (repeatable)
    #[arg(long, value_name = "key=value")]
    pub data: Vec<String>,
}

#[derive(Subcommand, Debug)]
pub enum TemplatesCmd {
    /// List templates by name
    List,
    /// Show a template
    Get { id: String },
    /// Create a template from flags and/or a JSON/YAML file
    #[command(
        after_help = "Examples:\n  pushee templates create --name \"Order shipped\" --title \"Your order shipped\" --body \"Track it in the app.\"\n  pushee templates create --file template.yaml"
    )]
    Create {
        #[command(flatten)]
        fields: TemplateFields,
    },
    /// Change fields of a template (a field set to null in the file is cleared)
    Update {
        id: String,
        #[command(flatten)]
        fields: TemplateFields,
    },
    /// Delete a template
    Delete {
        id: String,
        /// do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum UsersCmd {
    /// Show a user, its aliases and devices
    Get {
        #[arg(value_name = "external-id")]
        external_id: String,
    },
    /// Set or remove aliases of a user
    #[command(
        after_help = "Examples:\n  pushee users aliases user-42 --set crm_id=C-1009 --remove onesignal_id"
    )]
    Aliases {
        #[arg(value_name = "external-id")]
        external_id: String,
        /// alias label=value (repeatable)
        #[arg(long, value_name = "label=value")]
        set: Vec<String>,
        /// alias label to remove (repeatable)
        #[arg(long, value_name = "label")]
        remove: Vec<String>,
    },
    /// Export everything stored about a user (GDPR access request), as JSON
    Export {
        #[arg(value_name = "external-id")]
        external_id: String,
        /// write the export to this file
        #[arg(long, value_name = "file")]
        out: Option<String>,
    },
    /// Erase a user and all their data (GDPR erasure)
    Delete {
        #[arg(value_name = "external-id")]
        external_id: String,
        /// do not ask for confirmation
        #[arg(long)]
        yes: bool,
        /// wait until the erasure has completed
        #[arg(long)]
        wait: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum WebhooksCmd {
    /// List webhook endpoints
    List,
    /// Show a webhook endpoint
    Get { id: String },
    /// Create a webhook endpoint (prints its signing secret once)
    #[command(
        after_help = "Examples:\n  pushee webhooks create --url https://hooks.example.com/pushee --events notification.sent,notification.failed"
    )]
    Create {
        /// public https URL
        #[arg(long)]
        url: Option<String>,
        /// event types, comma separated ("*" for all)
        #[arg(long, value_name = "types")]
        events: Vec<String>,
        /// a note
        #[arg(long)]
        description: Option<String>,
        /// create it disabled
        #[arg(long)]
        disabled: bool,
    },
    /// Change a webhook endpoint
    Update {
        id: String,
        /// new URL
        #[arg(long)]
        url: Option<String>,
        /// new event types, comma separated
        #[arg(long, value_name = "types")]
        events: Vec<String>,
        /// new note ("" clears it)
        #[arg(long)]
        description: Option<String>,
        /// enable it (also clears the failure streak)
        #[arg(long)]
        enable: bool,
        /// disable it
        #[arg(long)]
        disable: bool,
    },
    /// Delete a webhook endpoint
    Delete {
        id: String,
        /// do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
    /// Give an endpoint a new signing secret (printed once)
    #[command(name = "rotate-secret")]
    RotateSecret {
        id: String,
        /// hours the previous secret keeps signing, 0 to 72 (server default 24)
        #[arg(long = "grace-period-hours", value_name = "n")]
        grace_period_hours: Option<i64>,
    },
    /// Send a webhook.test event to an endpoint
    Test { id: String },
    /// Receive your project's webhook events locally and forward them to a local server
    #[command(
        long_about = "Creates a temporary webhook listener on the server and streams its events\n(Server-Sent Events). Every event is signed with the listener's own secret\nexactly like a real delivery, so your handler can verify Pushee-Signature\nwith the whsec_ secret printed at the start.\n\nWith --forward-to, each event is POSTed to that URL with the original\nheaders and the exact body bytes, and the answer's status is printed.\nThe server ends every stream after about 55 seconds; the CLI reconnects at\nonce with Last-Event-ID, so no event is lost. Ctrl-C deletes the listener.",
        after_help = "Examples:\n  pushee webhooks listen\n  pushee webhooks listen --events notification.sent,notification.failed --forward-to http://localhost:3000/webhooks/pushee"
    )]
    Listen {
        /// event types to receive, comma separated (default "*")
        #[arg(long, value_name = "types")]
        events: Vec<String>,
        /// local URL to POST every event to
        #[arg(long = "forward-to", value_name = "url")]
        forward_to: Option<String>,
        /// also print each event's JSON body
        #[arg(long = "print-body")]
        print_body: bool,
    },
}

/// Splits repeatable, comma-separated values ("a,b" "c" -> a b c), dropping empties.
pub fn split_list(v: &[String]) -> Vec<String> {
    v.iter()
        .flat_map(|s| s.split(','))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}
