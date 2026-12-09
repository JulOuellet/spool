use anyhow::{Context, bail};
use chrono::NaiveDate;
use clap::{Parser, Subcommand};
use reqwest::blocking::{Client, RequestBuilder, Response};
use spool_api::items::{CreateItem, ItemView, Status};
use spool_api::tasks::{self, CreateTask, TaskView};

const DEFAULT_ADDR: &str = "127.0.0.1:7878";

#[derive(Parser)]
#[command(name = "spool", version, about = "Manage the spool work queue")]
struct Cli {
    /// Print the daemon's JSON response instead of formatted text
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Add an item to the end of the queue
    Add {
        /// The item's title; quotes are optional
        #[arg(required = true)]
        title: Vec<String>,
        /// The task the item belongs to, by ref or id
        #[arg(long)]
        task: Option<String>,
    },
    /// Show the queue
    Queue,
    /// Manage tasks, which group work items
    Task {
        #[command(subcommand)]
        command: TaskCommand,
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
    },
    /// List tasks
    List,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let addr = std::env::var("SPOOL_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.to_owned());
    let items_url = format!("http://{addr}/items");
    let tasks_url = format!("http://{addr}/tasks");
    let client = Client::new();

    match cli.command {
        Command::Add { title, task } => {
            let body = CreateItem {
                title: title.join(" "),
                task,
            };
            let response = send(client.post(&items_url).json(&body), &addr)?;

            if cli.json {
                println!("{}", response.text()?);
            } else {
                let item: ItemView = response.json()?;
                println!(
                    "Added #{} at position {}: {}",
                    item.id, item.queue_pos, item.title
                );
            }
        }
        Command::Queue => {
            let response = send(client.get(&items_url), &addr)?;

            if cli.json {
                println!("{}", response.text()?);
            } else {
                let items: Vec<ItemView> = response.json()?;
                let tasks: Vec<TaskView> = send(client.get(&tasks_url), &addr)?.json()?;
                print_queue(&items, &tasks);
            }
        }
        Command::Task {
            command:
                TaskCommand::Add {
                    title,
                    reference,
                    link,
                    start,
                    due,
                },
        } => {
            let body = CreateTask {
                title: title.join(" "),
                reference,
                link,
                start_date: start,
                due_date: due,
            };
            let response = send(client.post(&tasks_url).json(&body), &addr)?;

            if cli.json {
                println!("{}", response.text()?);
            } else {
                let task: TaskView = response.json()?;
                println!("Created task #{}: {}", task.id, task.title);
            }
        }
        Command::Task {
            command: TaskCommand::List,
        } => {
            let response = send(client.get(&tasks_url), &addr)?;

            if cli.json {
                println!("{}", response.text()?);
            } else {
                let tasks: Vec<TaskView> = response.json()?;
                print_tasks(&tasks);
            }
        }
    }

    Ok(())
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

fn print_queue(items: &[ItemView], tasks: &[TaskView]) {
    if items.is_empty() {
        println!("The queue is empty.");
        return;
    }

    for item in items {
        println!(
            "{:>4}  {:<11}  {:<10}  {}",
            item.id,
            status_label(item.status),
            task_label(item.task_id, tasks),
            item.title
        );
    }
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
