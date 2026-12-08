use anyhow::{Context, bail};
use clap::{Parser, Subcommand};
use reqwest::blocking::{Client, RequestBuilder, Response};
use spool_api::items::{CreateItem, ItemView, Status};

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
    },
    /// Show the queue
    Queue,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let addr = std::env::var("SPOOL_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.to_owned());
    let items_url = format!("http://{addr}/items");
    let client = Client::new();

    match cli.command {
        Command::Add { title } => {
            let body = CreateItem {
                title: title.join(" "),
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
                print_queue(&items);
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

fn print_queue(items: &[ItemView]) {
    if items.is_empty() {
        println!("The queue is empty.");
        return;
    }

    for item in items {
        println!(
            "{:>4}  {:<11}  {}",
            item.id,
            status_label(item.status),
            item.title
        );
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
