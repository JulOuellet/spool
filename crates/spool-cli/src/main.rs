mod usage;

use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow, bail};
use chrono::NaiveDate;
use clap::{Parser, Subcommand};
use reqwest::Url;
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use spool_api::chat::{ChatScope, ChatView, MessageView, Role, SendMessage, SubagentStatus};
use spool_api::items::{
    AddDependency, CreateItem, EditItem, ItemView, SetStatus as SetItemStatus, Status,
};
use spool_api::requests::{CreateRequest, HandleRequest, Raiser, RequestView};
use spool_api::settings::Settings;
use spool_api::tasks::{
    self, CreateTask, EditTask, ListTasks, SetDir, SetDueDate, SetStatus, TaskView,
};

const DEFAULT_ADDR: &str = "127.0.0.1:7878";

#[derive(Parser)]
#[command(name = "spool", version = spool_api::BUILD, about = "Manage the spool work queue")]
struct Cli {
    /// Print the daemon's JSON response instead of formatted text
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Add an item to a task
    Add {
        /// The item's title; quotes are optional
        #[arg(required = true)]
        title: Vec<String>,
        /// The task the item belongs to, by ref or id
        #[arg(long)]
        task: Option<String>,
    },
    /// Show every item
    List,
    /// Show the queue: what is needed from the user, in order
    Queue,
    /// Put a queue item in the queue: something the user has to do or decide
    Ask {
        /// What is needed from the user; quotes are optional
        #[arg(required = true)]
        what: Vec<String>,
        /// The item it is about
        #[arg(long)]
        item: Option<i64>,
        /// The task it is about, by ref or id; the item's task or your own when omitted
        #[arg(long)]
        task: Option<String>,
        /// Put it first instead of last
        #[arg(long, conflicts_with = "at")]
        front: bool,
        /// Put it at this position, counted from 1
        #[arg(long)]
        at: Option<usize>,
    },
    /// As the user: take a queue item out once it has been dealt with, which tells the
    /// manager who raised it
    Handled {
        /// The queue item's id, as `spool queue` shows it
        id: i64,
        /// The answer to pass on to the manager who raised it
        #[arg(long)]
        reply: Option<String>,
    },
    /// Take back a queue item that no longer applies; nobody is told
    Withdraw {
        /// The queue item's id, as `spool queue` shows it
        id: i64,
    },
    /// Mark an item as in progress
    Start { id: i64 },
    /// Mark an item as done
    Done { id: i64 },
    /// Mark an item as blocked
    Block { id: i64 },
    /// Put an item back to todo
    Todo { id: i64 },
    /// Change an item's title
    Edit {
        id: i64,
        /// The new title; quotes are optional
        #[arg(required = true)]
        title: Vec<String>,
    },
    /// Remove an item for good
    Remove { id: i64 },
    /// Say that an item must wait for another item of the same task
    Depend {
        id: i64,
        /// The item that must be finished first
        #[arg(long)]
        on: i64,
        /// Remove the dependency instead of adding it
        #[arg(long)]
        remove: bool,
    },
    /// Manage tasks, which group work items
    Task {
        #[command(subcommand)]
        command: TaskCommand,
    },
    /// Show the settings, or change one
    Settings {
        #[command(subcommand)]
        command: Option<SettingsCommand>,
    },
    /// As the main manager, tell a task's manager what to do; its answer comes back later
    Tell {
        /// The task, by ref or id
        task: String,
        /// What to tell its manager; quotes are optional
        #[arg(required = true)]
        message: Vec<String>,
    },
    /// Show the end of the conversation with a manager, and what it is doing
    Chat {
        /// The task whose manager is meant, by ref or id; the main manager without it
        task: Option<String>,
        /// How many messages to show
        #[arg(long, default_value_t = 10)]
        last: usize,
    },
    /// Show how much of the user's Claude plan is used and when each limit resets
    Usage,
}

#[derive(Subcommand)]
enum SettingsCommand {
    /// Set or clear the folder that tasks without one of their own are worked on in
    TaskDir {
        /// The folder; a relative path is taken from the current folder
        #[arg(required_unless_present = "clear", conflicts_with = "clear")]
        dir: Option<PathBuf>,
        /// Go back to having no default
        #[arg(long)]
        clear: bool,
    },
}

#[derive(Subcommand)]
enum TaskCommand {
    /// Create a task
    Add {
        /// The task's title; quotes are optional
        #[arg(required = true)]
        title: Vec<String>,
        /// Short unique key, such as a Jira epic key
        #[arg(long = "ref")]
        reference: Option<String>,
        /// URL of the task in another tool
        #[arg(long)]
        link: Option<String>,
        /// First day of work as YYYY-MM-DD; today when omitted
        #[arg(long)]
        start: Option<NaiveDate>,
        /// Due date as YYYY-MM-DD
        #[arg(long)]
        due: Option<NaiveDate>,
        /// The folder the task's work happens in, where its manager runs
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// List tasks
    List {
        /// Include archived tasks
        #[arg(long)]
        all: bool,
    },
    /// Change a task's title, ref, link or dates; what is not named stays as it is
    Edit {
        task: String,
        #[arg(long)]
        title: Option<String>,
        /// Short unique key, such as a Jira epic key
        #[arg(long = "ref", conflicts_with = "no_ref")]
        reference: Option<String>,
        /// Remove the ref
        #[arg(long)]
        no_ref: bool,
        /// URL of the task in another tool
        #[arg(long, conflicts_with = "no_link")]
        link: Option<String>,
        /// Remove the link
        #[arg(long)]
        no_link: bool,
        /// First day of work as YYYY-MM-DD
        #[arg(long)]
        start: Option<NaiveDate>,
        /// Due date as YYYY-MM-DD
        #[arg(long, conflicts_with = "no_due")]
        due: Option<NaiveDate>,
        /// Remove the due date
        #[arg(long)]
        no_due: bool,
    },
    /// Mark a task as done; it stays visible
    Done { task: String },
    /// Put a done or archived task back to open
    Reopen { task: String },
    /// Hide a task from the views without deleting it
    Archive { task: String },
    /// Set or clear a task's due date
    Due {
        task: String,
        /// The new due date as YYYY-MM-DD
        #[arg(required_unless_present = "clear", conflicts_with = "clear")]
        date: Option<NaiveDate>,
        /// Remove the due date
        #[arg(long)]
        clear: bool,
    },
    /// Set or clear the folder a task's work happens in
    Dir {
        task: String,
        /// The folder; a relative path is taken from the current folder
        #[arg(required_unless_present = "clear", conflicts_with = "clear")]
        dir: Option<PathBuf>,
        /// Remove the folder
        #[arg(long)]
        clear: bool,
    },
    /// Delete a task and its items for good
    Delete { task: String },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let addr = std::env::var("SPOOL_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.to_owned());
    let items_url = format!("http://{addr}/items");
    let tasks_url = format!("http://{addr}/tasks");
    let queue_url = format!("http://{addr}/queue");
    // spoold refuses a CLI of another build, which may not mean what it understands.
    let build = HeaderValue::from_static(spool_api::BUILD);
    let client = Client::builder()
        .default_headers(HeaderMap::from_iter([(
            HeaderName::from_static(spool_api::BUILD_HEADER),
            build,
        )]))
        .build()?;

    match cli.command {
        Command::Add { title, task } => {
            let Some(task) = task else {
                bail!(
                    "an item belongs to a task: name it with --task. \
                     For something the user has to do or decide, use `spool ask`"
                );
            };
            let body = CreateItem {
                title: title.join(" "),
                task,
            };
            let response = send(client.post(&items_url).json(&body), &addr)?;

            if cli.json {
                println!("{}", response.text()?);
            } else {
                let item: ItemView = response.json()?;
                println!("Added #{}: {}", item.id, item.title);
            }
        }
        Command::List => {
            let response = send(client.get(&items_url), &addr)?;

            if cli.json {
                println!("{}", response.text()?);
            } else {
                let items: Vec<ItemView> = response.json()?;
                let tasks: Vec<TaskView> = send(client.get(&tasks_url), &addr)?.json()?;
                print_items(&items, &tasks);
            }
        }
        Command::Queue => {
            let response = send(client.get(&queue_url), &addr)?;

            if cli.json {
                println!("{}", response.text()?);
            } else {
                let queue: Vec<RequestView> = response.json()?;
                let tasks: Vec<TaskView> = send(client.get(&tasks_url), &addr)?.json()?;
                print_queue(&queue, &tasks);
            }
        }
        Command::Ask {
            what,
            item,
            task,
            front,
            at,
        } => {
            let body = CreateRequest {
                body: what.join(" "),
                raised_by: raiser()?,
                task,
                item,
                position: if front { Some(1) } else { at },
            };
            let response = send(client.post(&queue_url).json(&body), &addr)?;

            if cli.json {
                println!("{}", response.text()?);
            } else {
                let request: RequestView = response.json()?;
                println!(
                    "Queue item {} is at position {} of the queue: {}",
                    request.id, request.position, request.body
                );
                if request.raised_by != Raiser::User {
                    println!(
                        "You will get a message when the user has handled it; do not wait for it."
                    );
                }
            }
        }
        Command::Handled { id, reply } => {
            if raiser()? != Raiser::User {
                bail!(
                    "only the user handles queue items; \
                     `spool withdraw` takes back one that no longer applies"
                );
            }
            let url = format!("{queue_url}/{id}/handled");
            send(client.post(url).json(&HandleRequest { reply }), &addr)?;
            if !cli.json {
                println!("Queue item {id} is handled");
            }
        }
        Command::Withdraw { id } => {
            send(client.delete(format!("{queue_url}/{id}")), &addr)?;
            if !cli.json {
                println!("Queue item {id} is withdrawn");
            }
        }
        Command::Start { id } => set_item_status(&client, &addr, id, Status::InProgress, cli.json)?,
        Command::Done { id } => set_item_status(&client, &addr, id, Status::Done, cli.json)?,
        Command::Block { id } => set_item_status(&client, &addr, id, Status::Blocked, cli.json)?,
        Command::Todo { id } => set_item_status(&client, &addr, id, Status::Todo, cli.json)?,
        Command::Edit { id, title } => {
            let body = EditItem {
                title: Some(title.join(" ")),
            };
            let response = send(client.patch(format!("{items_url}/{id}")).json(&body), &addr)?;

            if cli.json {
                println!("{}", response.text()?);
            } else {
                let item: ItemView = response.json()?;
                println!("Changed #{}: {}", item.id, item.title);
            }
        }
        Command::Remove { id } => {
            send(client.delete(format!("{items_url}/{id}")), &addr)?;
            if !cli.json {
                println!("Removed #{id}");
            }
        }
        Command::Depend { id, on, remove } => {
            let url = format!("{items_url}/{id}/dependencies");
            let response = if remove {
                send(client.delete(format!("{url}/{on}")), &addr)?
            } else {
                send(
                    client.post(url).json(&AddDependency { depends_on: on }),
                    &addr,
                )?
            };

            if cli.json {
                println!("{}", response.text()?);
            } else if remove {
                println!("#{id} no longer depends on #{on}");
            } else {
                println!("#{id} now depends on #{on}");
            }
        }
        Command::Task { command } => run_task(command, &client, &addr, cli.json)?,
        Command::Settings { command } => run_settings(command, &client, &addr, cli.json)?,
        Command::Tell { task, message } => {
            // spoold sets this for the managers it runs.
            if std::env::var("SPOOL_MANAGER").as_deref() != Ok("root") {
                bail!("only the main manager tells task managers what to do");
            }
            let url = format!("http://{addr}/chat/instructions");
            let scope = ChatScope {
                task: Some(task),
                chat: None,
            };
            let body = SendMessage {
                body: message.join(" "),
                images: Vec::new(),
            };
            send(client.post(url).query(&scope).json(&body), &addr)?;
            if !cli.json {
                println!("Told. The answer will reach you as a message; do not wait for it.");
            }
        }
        Command::Chat { task, last } => {
            let of_task = task.is_some();
            let scope = ChatScope { task, chat: None };
            let response = send(
                client.get(format!("http://{addr}/chat")).query(&scope),
                &addr,
            )?;
            if cli.json {
                println!("{}", response.text()?);
            } else {
                print_chat(&response.json()?, of_task, last);
            }
        }
        Command::Usage => usage::run(&client, &addr, cli.json)?,
    }

    Ok(())
}

/// Who runs this command: the manager or the standalone chat spoold started it for, or one
/// of its subagents, which inherit `SPOOL_MANAGER`; the user without it.
fn raiser() -> anyhow::Result<Raiser> {
    match std::env::var("SPOOL_MANAGER") {
        Err(_) => Ok(Raiser::User),
        Ok(manager) => raiser_named(&manager),
    }
}

/// What spoold sets `SPOOL_MANAGER` to: `root`, a task's id, or `chat:` and the id of a
/// standalone chat.
fn raiser_named(manager: &str) -> anyhow::Result<Raiser> {
    let id = |text: &str| {
        text.parse().with_context(|| {
            format!("SPOOL_MANAGER is neither `root`, a task id nor `chat:<id>`: {manager}")
        })
    };
    Ok(match manager.strip_prefix("chat:") {
        Some(chat) => Raiser::StandaloneChat { chat_id: id(chat)? },
        None if manager == "root" => Raiser::RootManager,
        None => Raiser::TaskManager {
            task_id: id(manager)?,
        },
    })
}

fn set_item_status(
    client: &Client,
    addr: &str,
    id: i64,
    status: Status,
    json: bool,
) -> anyhow::Result<()> {
    let url = format!("http://{addr}/items/{id}/status");
    let response = send(client.put(url).json(&SetItemStatus { status }), addr)?;

    if json {
        println!("{}", response.text()?);
    } else {
        let item: ItemView = response.json()?;
        println!(
            "#{} is now {}: {}",
            item.id,
            status_label(item.status),
            item.title
        );

        if status == Status::InProgress && !item.depends_on.is_empty() {
            let all: Vec<ItemView> =
                send(client.get(format!("http://{addr}/items")), addr)?.json()?;
            let waiting = waiting_on(&item, &all);
            if !waiting.is_empty() {
                eprintln!("Warning: #{} is still waiting on {waiting}", item.id);
            }
        }
    }
    Ok(())
}

/// Runs `spool task ...`. In every command but `add`, the task is named by ref or by id.
fn run_task(command: TaskCommand, client: &Client, addr: &str, json: bool) -> anyhow::Result<()> {
    let tasks_url = format!("http://{addr}/tasks");

    let (response, verb) = match command {
        TaskCommand::Add {
            title,
            reference,
            link,
            start,
            due,
            dir,
        } => {
            let body = CreateTask {
                dir: dir.as_deref().map(absolute).transpose()?,
                title: title.join(" "),
                reference,
                link,
                start_date: start,
                due_date: due,
            };
            (send(client.post(&tasks_url).json(&body), addr)?, "Created")
        }
        TaskCommand::List { all } => {
            let query = ListTasks { archived: all };
            let response = send(client.get(&tasks_url).query(&query), addr)?;

            if json {
                println!("{}", response.text()?);
            } else {
                let tasks: Vec<TaskView> = response.json()?;
                print_tasks(&tasks);
            }
            return Ok(());
        }
        TaskCommand::Edit {
            task,
            title,
            reference,
            no_ref,
            link,
            no_link,
            start,
            due,
            no_due,
        } => {
            let body = EditTask {
                title,
                reference: reference.map(Some).or(no_ref.then_some(None)),
                link: link.map(Some).or(no_link.then_some(None)),
                start_date: start,
                due_date: due.map(Some).or(no_due.then_some(None)),
            };
            let nothing = body.title.is_none()
                && body.reference.is_none()
                && body.link.is_none()
                && body.start_date.is_none()
                && body.due_date.is_none();
            if nothing {
                bail!("nothing to change; see `spool task edit --help`");
            }
            let url = task_url(addr, &task, None)?;
            (send(client.patch(url).json(&body), addr)?, "Changed")
        }
        TaskCommand::Done { task } => (
            set_status(client, addr, &task, tasks::Status::Done)?,
            "Marked done",
        ),
        TaskCommand::Reopen { task } => (
            set_status(client, addr, &task, tasks::Status::Open)?,
            "Reopened",
        ),
        TaskCommand::Archive { task } => (
            set_status(client, addr, &task, tasks::Status::Archived)?,
            "Archived",
        ),
        TaskCommand::Due { task, date, .. } => {
            let url = task_url(addr, &task, Some("due-date"))?;
            let body = SetDueDate { due_date: date };
            let verb = if date.is_some() {
                "Moved the due date of"
            } else {
                "Cleared the due date of"
            };
            (send(client.put(url).json(&body), addr)?, verb)
        }
        TaskCommand::Dir { task, dir, .. } => {
            let url = task_url(addr, &task, Some("dir"))?;
            let body = SetDir {
                dir: dir.as_deref().map(absolute).transpose()?,
            };
            let verb = if body.dir.is_some() {
                "Set the folder of"
            } else {
                "Cleared the folder of"
            };
            (send(client.put(url).json(&body), addr)?, verb)
        }
        TaskCommand::Delete { task } => {
            send(client.delete(task_url(addr, &task, None)?), addr)?;
            if !json {
                println!("Deleted task {task} and its items");
            }
            return Ok(());
        }
    };

    if json {
        println!("{}", response.text()?);
    } else {
        let task: TaskView = response.json()?;
        println!("{verb} task #{}: {}", task.id, task.title);
    }
    Ok(())
}

fn run_settings(
    command: Option<SettingsCommand>,
    client: &Client,
    addr: &str,
    json: bool,
) -> anyhow::Result<()> {
    let url = format!("http://{addr}/settings");
    let response = match command {
        None => send(client.get(&url), addr)?,
        Some(SettingsCommand::TaskDir { dir, .. }) => {
            // Settings are saved as one document, so the others are read first and sent back.
            let mut settings: Settings = send(client.get(&url), addr)?.json()?;
            settings.default_task_dir = dir.as_deref().map(absolute).transpose()?;
            send(client.put(&url).json(&settings), addr)?
        }
    };

    if json {
        println!("{}", response.text()?);
    } else {
        let settings: Settings = response.json()?;
        let dir = settings.default_task_dir.as_deref().unwrap_or("(none)");
        println!("Default task folder: {dir}");
    }
    Ok(())
}

// spoold may run in another folder, so it is always given the full path.
fn absolute(dir: &Path) -> anyhow::Result<String> {
    let path =
        std::path::absolute(dir).with_context(|| format!("cannot resolve {}", dir.display()))?;
    Ok(path.to_string_lossy().into_owned())
}

fn set_status(
    client: &Client,
    addr: &str,
    task: &str,
    status: tasks::Status,
) -> anyhow::Result<Response> {
    let url = task_url(addr, task, Some("status"))?;
    send(client.put(url).json(&SetStatus { status }), addr)
}

// Built segment by segment so that a ref containing `/` or spaces is escaped.
fn task_url(addr: &str, task: &str, action: Option<&str>) -> anyhow::Result<Url> {
    let mut url = Url::parse(&format!("http://{addr}"))?;
    url.path_segments_mut()
        .map_err(|()| anyhow!("invalid address: {addr}"))?
        .push("tasks")
        .push(task)
        .extend(action);
    Ok(url)
}

/// How the end of a subagent reads in a printed conversation, such as
/// `subagent finished (#12 Add the endpoint): It is in.`
fn subagent_line(message: &MessageView) -> String {
    let mut line = String::from("subagent");
    if let Some(subagent) = &message.subagent {
        let how = match subagent.status {
            SubagentStatus::Failed => "failed",
            SubagentStatus::Stopped => "stopped",
            SubagentStatus::Finished | SubagentStatus::Running => "finished",
        };
        line.push_str(&format!(" {how} ({})", subagent.description));
    }
    if !message.body.is_empty() {
        line.push_str(&format!(": {}", message.body));
    }
    line
}

fn print_chat(view: &ChatView, of_task: bool, last: usize) {
    let skipped = view.messages.len().saturating_sub(last);
    if skipped > 0 {
        println!("({skipped} earlier messages not shown)\n");
    }
    for message in &view.messages[skipped..] {
        match (message.role, message.from_task) {
            (Role::User, _) if message.images.is_empty() => println!("user: {}\n", message.body),
            (Role::User, _) => {
                let images = message.images.len();
                println!("user: {} [{images} image(s) attached]\n", message.body)
            }
            (Role::Queue, _) => println!("user, through the queue: {}\n", message.body),
            (Role::Manager, _) => println!("manager: {}\n", message.body),
            (Role::Tool, _) => println!("  $ {}", message.body),
            (Role::Peer, Some(task)) => println!("manager of task {task}: {}\n", message.body),
            (Role::Peer, None) if of_task => println!("main manager: {}\n", message.body),
            (Role::Peer, None) => println!("manager of a deleted task: {}\n", message.body),
            (Role::Subagent, _) => println!("{}\n", subagent_line(message)),
        }
    }
    if let Some(approval) = &view.approval {
        println!("Waiting for the user to approve: {}", approval.summary);
    } else if view.busy {
        println!("The manager is working.");
    } else {
        println!("The manager is idle.");
    }
    if let Some(error) = &view.error {
        println!("Error: {error}");
    }
}

fn send(request: RequestBuilder, addr: &str) -> anyhow::Result<Response> {
    let response = request
        .send()
        .with_context(|| format!("could not reach spoold at {addr}; is it running?"))?;

    if response.status().is_success() {
        return Ok(response);
    }

    let status = response.status();
    let message = response.text().unwrap_or_default();
    bail!("spoold refused the request ({status}): {message}")
}

fn print_items(items: &[ItemView], tasks: &[TaskView]) {
    if items.is_empty() {
        println!("There are no items.");
        return;
    }

    for item in items {
        println!(
            "{:>4}  {:<11}  {:<10}  {}{}",
            item.id,
            status_label(item.status),
            task_label(item.task_id, tasks),
            item.title,
            waiting_note(item, items)
        );
    }
}

fn print_queue(queue: &[RequestView], tasks: &[TaskView]) {
    if queue.is_empty() {
        println!("The queue is empty.");
        return;
    }

    for request in queue {
        let raised_by = match request.raised_by {
            Raiser::User => "the user".to_owned(),
            Raiser::RootManager => "the main manager".to_owned(),
            Raiser::TaskManager { task_id } => {
                format!("the manager of {}", task_label(Some(task_id), tasks))
            }
            // The user's standalone chats are not the managers' to know: no name.
            Raiser::StandaloneChat { .. } => "a chat of the user's".to_owned(),
        };
        let item = request
            .item_id
            .map_or(String::new(), |id| format!(", item #{id}"));
        println!(
            "{:>2}.  [{}]  {}",
            request.position, request.id, request.body
        );
        println!(
            "       by {raised_by}; task {}{item}",
            task_label(request.task_id, tasks)
        );
    }
}

fn waiting_note(item: &ItemView, all: &[ItemView]) -> String {
    let waiting = waiting_on(item, all);
    if waiting.is_empty() || item.status == Status::Done {
        String::new()
    } else {
        format!("  (waiting on {waiting})")
    }
}

// The item's unfinished dependencies, as "#4, #7".
fn waiting_on(item: &ItemView, all: &[ItemView]) -> String {
    let open: Vec<String> = all
        .iter()
        .filter(|other| item.depends_on.contains(&other.id) && other.status != Status::Done)
        .map(|other| format!("#{}", other.id))
        .collect();
    open.join(", ")
}

// A task shows as its ref, or as #id when it has none.
fn task_label(task_id: Option<i64>, tasks: &[TaskView]) -> String {
    let Some(task_id) = task_id else {
        return "-".to_owned();
    };
    tasks
        .iter()
        .find(|task| task.id == task_id)
        .and_then(|task| task.reference.clone())
        .unwrap_or_else(|| format!("#{task_id}"))
}

fn print_tasks(tasks: &[TaskView]) {
    if tasks.is_empty() {
        println!("There are no tasks.");
        return;
    }

    for task in tasks {
        let due = task
            .due_date
            .map_or("no due date".to_owned(), |due| format!("due {due}"));
        println!(
            "{:>4}  {:<10}  {:<8}  {:<14}  {}",
            task.id,
            task.reference.as_deref().unwrap_or("-"),
            task_status_label(task.status),
            due,
            task.title
        );
    }
}

fn task_status_label(status: tasks::Status) -> &'static str {
    match status {
        tasks::Status::Open => "open",
        tasks::Status::Done => "done",
        tasks::Status::Archived => "archived",
    }
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::Todo => "todo",
        Status::InProgress => "in progress",
        Status::Blocked => "blocked",
        Status::Done => "done",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spool_manager_names_the_root_manager_a_task_or_a_standalone_chat() {
        assert_eq!(raiser_named("root").unwrap(), Raiser::RootManager);
        assert_eq!(
            raiser_named("12").unwrap(),
            Raiser::TaskManager { task_id: 12 }
        );
        assert_eq!(
            raiser_named("chat:3").unwrap(),
            Raiser::StandaloneChat { chat_id: 3 }
        );
        assert!(raiser_named("chat:").is_err());
        assert!(raiser_named("main").is_err());
    }
}
