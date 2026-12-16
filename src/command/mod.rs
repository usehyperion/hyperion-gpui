//! Slash commands typed into the chat input.

mod args;

use anyhow::{Result, anyhow};
use gpui_kit::*;

use self::args::{Arg, ArgKind, Args, parse_args};
use crate::badge;
use crate::chat::Chat;
use crate::workspace::Workspace;

/// Where a command was typed.
pub struct Target {
    pub chat: Entity<Chat>,
    pub workspace: WeakEntity<Workspace>,
}

type Run = fn(&Args, &Target, &mut Window, &mut App) -> Task<Result<()>>;

pub struct Command {
    pub name: &'static str,
    pub description: &'static str,
    pub args: &'static [Arg],
    run: Run,
}

pub static COMMANDS: &[Command] = &[
    Command {
        name: "join",
        description: "Join a channel",
        args: &[Arg::new("channel", ArgKind::User)],
        run: |args, target, window, cx| {
            let login = args.text("channel").unwrap_or_default().to_owned();
            update_workspace(target, window, cx, |workspace, window, cx| {
                workspace.open(&login, window, cx)
            })
        },
    },
    Command {
        name: "leave",
        description: "Leave the current channel",
        args: &[],
        run: |_, target, window, cx| {
            let login = target.chat.read(cx).login().to_owned();
            update_workspace(target, window, cx, |workspace, window, cx| {
                workspace.leave(&login, window, cx)
            })
        },
    },
    Command {
        name: "me",
        description: "Express an action in the third person",
        args: &[Arg::new("message", ArgKind::Text)],
        run: |args, target, _, cx| {
            // The only slash command Twitch still accepts in a chat message
            let text = format!("/me {}", args.text("message").unwrap_or_default());
            target.chat.update(cx, |chat, cx| chat.send(text, cx))
        },
    },
    Command {
        name: "reload-badges",
        description: "Reload the channel's badges and the global ones",
        args: &[],
        run: |_, target, _, cx| {
            let chat = target.chat.clone();
            let channel = chat.update(cx, |chat, cx| chat.load_badges(true, cx));
            let global = badge::load_global(true, cx);

            cx.spawn(async move |cx| {
                channel.await?;
                global.await?;
                chat.update(cx, |chat, cx| chat.notice("Reloaded badges.", cx));
                Ok(())
            })
        },
    },
];

/// Runs a command from what was typed after the `/`, such as `join forsen`.
pub fn execute(line: &str, target: &Target, window: &mut Window, cx: &mut App) -> Task<Result<()>> {
    let (name, input) = line.split_once(char::is_whitespace).unwrap_or((line, ""));

    let Some(command) = COMMANDS
        .iter()
        .find(|command| command.name.eq_ignore_ascii_case(name))
    else {
        return Task::ready(Err(anyhow!("Unknown command: /{name}.")));
    };

    match parse_args(command.args, input) {
        Ok(args) => (command.run)(&args, target, window, cx),
        Err(err) => Task::ready(Err(err)),
    }
}

fn update_workspace(
    target: &Target,
    window: &mut Window,
    cx: &mut App,
    update: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>),
) -> Task<Result<()>> {
    let result = target
        .workspace
        .update(cx, |workspace, cx| update(workspace, window, cx));

    Task::ready(result.map_err(|_| anyhow!("The app is closing.")))
}
