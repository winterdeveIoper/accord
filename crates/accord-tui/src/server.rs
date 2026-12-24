//! Server settings: its name, channels, roles, members, bans, invites and
//! emoji. Discord refuses what this account may not do, and says so.

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use yapfast_core::application::{ROLE_COLORS, ROLE_PERMISSIONS, emoji_name};
use yapfast_discord::{
    ready::PRIVATE,
    server_settings::Role,
    service::{ChannelSettings, Discord},
};

use crate::{
    app::{Action, App, Kind},
    menu::{Ask, Item, Page, Pick},
};

/// Something to name or write, once it's typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Each with the server's id first, then what's changed.
    ServerName(String),
    /// Of a kind Discord numbers: 0 text, 2 voice, 4 a category.
    NewChannel(String, u8),
    NewRole(String),
    RoleName(String, String),
    EmojiName(String, String),
    /// From a picture's path, whose name it takes.
    NewEmoji(String),
    /// As `#rrggbb`.
    RoleColour(String, String),
    Nick(String, String),
    /// By the channel's id, and whether it's a text channel.
    ChannelName(String, bool),
    Topic(String),
}

impl Change {
    pub fn title(&self) -> &'static str {
        match self {
            Self::ServerName(_) => "The server's new name",
            Self::NewChannel(..) => "The new channel's name",
            Self::NewRole(_) => "The new role's name",
            Self::RoleName(..) => "The role's new name",
            Self::EmojiName(..) => "The emoji's new name",
            Self::NewEmoji(_) => "Path of the picture",
            Self::RoleColour(..) => "Colour, as #3498db",
            Self::Nick(..) => "Their nickname (- for none)",
            Self::ChannelName(..) => "The channel's new name",
            Self::Topic(_) => "The channel's topic (- for none)",
        }
    }

    pub async fn make(self, discord: Discord, text: String) -> Result<()> {
        let text = text.trim();
        // An empty answer is one taken back, so none is written so.
        let or_none = if text == "-" { "" } else { text };
        match self {
            Self::ServerName(guild) => discord
                .save_guild_settings(&guild, &json!({"name": text}))
                .await
                .map(drop),
            Self::NewChannel(guild, kind) => {
                let settings = ChannelSettings {
                    name: text.into(),
                    ..ChannelSettings::default()
                };
                discord
                    .create_channel(&guild, kind, None, None, &settings)
                    .await
                    .map(drop)
            }
            Self::NewRole(guild) => discord
                .create_role(&guild, &json!({"name": text}))
                .await
                .map(drop),
            Self::RoleName(guild, role) => {
                let body = json!({"name": text});
                discord.save_roles(&guild, &[], Some((&role, &body))).await
            }
            Self::EmojiName(guild, emoji) => discord.rename_emoji(&guild, &emoji, text).await,
            Self::NewEmoji(guild) => {
                let path = crate::text::path(text).context("that isn't a path")?;
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                let name = emoji_name(&stem);
                let image = move || yapfast_core::discord_text::emoji_image(&path);
                let image = tokio::task::spawn_blocking(image).await?;
                let image = image.map_err(|reason| anyhow!(reason))?;
                discord.create_emoji(&guild, &name, &image).await.map(drop)
            }
            Self::RoleColour(guild, role) => {
                let digits = text.trim_start_matches('#');
                let colour = u32::from_str_radix(digits, 16)
                    .ok()
                    .filter(|_| digits.len() == 6)
                    .context("a colour looks like #3498db")?;
                let body = colour_body(colour);
                discord.save_roles(&guild, &[], Some((&role, &body))).await
            }
            Self::Nick(guild, user) => discord.set_member_nick(&guild, &user, or_none).await,
            Self::ChannelName(channel, is_text) => {
                // Its other settings are sent too, so they have to be known.
                let mut settings = discord.channel_settings(&channel).await?;
                settings.name = text.into();
                discord
                    .edit_channel(&channel, is_text, &settings, false)
                    .await
            }
            Self::Topic(channel) => {
                let mut settings = discord.channel_settings(&channel).await?;
                settings.topic = or_none.into();
                discord.edit_channel(&channel, true, &settings, false).await
            }
        }
    }
}

/// A change of a role that shows before Discord took it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleEdit {
    /// Gives a permission or takes it back, by its bit's number.
    Permission(u32),
    /// Lists its members apart.
    Hoist,
    Mentionable,
    /// 0 for none.
    Colour(u32),
}

/// A role's colour as Discord takes it, in place of a gradient too.
fn colour_body(colour: u32) -> Value {
    json!({"color": colour, "colors": {
        "primary_color": colour, "secondary_color": null, "tertiary_color": null,
    }})
}

/// What's done to a server or someone in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Moderation {
    DeleteChannel(String),
    DeleteRole(String, String),
    DeleteEmoji(String, String),
    RevokeInvite(String),
    Leave(String),
    Kick(String, String),
    Ban(String, String),
    Unban(String, String),
    /// For so many minutes; 0 ends it.
    TimeOut(String, String, u64),
    /// Gives a role, or takes it away.
    Role {
        guild: String,
        user: String,
        role: String,
        give: bool,
    },
}

impl Moderation {
    pub async fn act(self, discord: Discord) -> Result<()> {
        match self {
            Self::DeleteChannel(channel) => discord.delete_channel(&channel).await,
            Self::DeleteRole(guild, role) => discord.delete_role(&guild, &role).await,
            Self::DeleteEmoji(guild, emoji) => discord.delete_emoji(&guild, &emoji).await,
            Self::RevokeInvite(code) => discord.revoke_invite(&code).await,
            Self::Leave(guild) => discord.leave_server(&guild).await,
            Self::Kick(guild, user) => discord.kick(&guild, &user, "").await,
            // What they wrote stays.
            Self::Ban(guild, user) => discord.ban(&guild, &user, 0, "").await,
            Self::Unban(guild, user) => discord.unban(&guild, &user).await,
            Self::TimeOut(guild, user, minutes) => {
                let now = chrono::Utc::now().timestamp_millis() as u64;
                let until = (minutes > 0).then(|| now + minutes * 60_000);
                discord.time_out(&guild, &user, until, "").await
            }
            Self::Role {
                guild,
                user,
                role,
                give,
            } => discord.member_role(&guild, &user, &role, give).await,
        }
    }
}

/// The lists only Discord has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listing {
    Invites,
    Bans,
    Emoji,
}

impl Listing {
    pub fn title(self) -> &'static str {
        match self {
            Self::Invites => "Invites",
            Self::Bans => "Bans",
            Self::Emoji => "Emoji",
        }
    }

    pub async fn fetch(self, discord: Discord, guild: String) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        match self {
            Self::Invites => {
                for invite in discord.guild_invites(&guild).await? {
                    let channel = invite.channel.map_or(String::new(), |(_, name)| name);
                    let by = invite.inviter.map_or(String::new(), |by| by.username);
                    let note = format!("#{channel}, by {by}, used {} times", invite.uses);
                    let revoke = Moderation::RevokeInvite(invite.code.clone());
                    items.push(sure(
                        &invite.code,
                        &note,
                        &format!("Revoke the invite {}", invite.code),
                        revoke,
                    ));
                }
            }
            Self::Bans => {
                // shortcut: the first page Discord gives, which is 1000.
                for ban in discord.bans(&guild, None).await? {
                    let note = ban.reason.unwrap_or_default();
                    let name = ban.user.username;
                    let unban = Moderation::Unban(guild.clone(), ban.user.id);
                    items.push(sure(&name, &note, &format!("Unban {name}"), unban));
                }
            }
            Self::Emoji => {
                items.push(change(
                    "+ Upload an emoji…",
                    Change::NewEmoji(guild.clone()),
                ));
                for emoji in discord.guild_emojis(&guild).await? {
                    let picture =
                        yapfast_discord::ready::custom_emoji(&emoji.id, emoji.animated, 128);
                    let name = format!(":{}:", emoji.name);
                    let rename = Change::EmojiName(guild.clone(), emoji.id.clone());
                    items
                        .push(change(format!("{name} rename…"), rename).picturing(picture.clone()));
                    let delete = Moderation::DeleteEmoji(guild.clone(), emoji.id);
                    let what = format!("Delete {name}");
                    items.push(
                        sure(&format!("{name} delete…"), "", &what, delete).picturing(picture),
                    );
                }
            }
        }
        Ok(items)
    }
}

fn change(label: impl AsRef<str>, change: Change) -> Item {
    Item::new(label, "", Pick::Show(Page::Ask(Ask::Change(change))))
}

/// An item that asks before it does something.
fn sure(label: &str, note: &str, what: &str, action: Moderation) -> Item {
    let action = Box::new(Action::Moderate(action));
    Item::new(label, note, Pick::Show(Page::Sure(what.into(), action)))
}

impl App {
    pub fn server_items(&self, guild: &str) -> Vec<Item> {
        let Some(server) = self.server(guild) else {
            return vec![Item::heading("This server is gone.")];
        };
        let id = || guild.to_owned();
        let list = |listing: Listing| {
            let action = Action::List(id(), listing);
            Item::new(format!("{}…", listing.title()), "", Pick::Do(action))
        };
        let mut items = Vec::new();
        if let Some(open) = self.open.as_ref().filter(|open| open.guild == guild) {
            items.push(Item::new(
                "Invite people",
                "copies a link that works for 7 days",
                Pick::Do(Action::NewInvite(open.id.clone())),
            ));
        }
        items.extend([
            Item::new("Channels…", "", Pick::Show(Page::Channels(id()))),
            Item::new("Roles…", "", Pick::Do(Action::Roles(id()))),
            list(Listing::Invites),
            list(Listing::Bans),
            list(Listing::Emoji),
            Item::new("Audit log…", "", Pick::Do(Action::Audit(id(), None))),
            change("Rename the server…", Change::ServerName(id())),
            sure(
                "Leave the server…",
                "",
                &format!("Leave {}", server.name),
                Moderation::Leave(id()),
            ),
        ]);
        items
    }

    pub fn channels_items(&self, guild: &str) -> Vec<Item> {
        let id = || guild.to_owned();
        let mut items = vec![
            change("+ New text channel…", Change::NewChannel(id(), 0)),
            change("+ New voice channel…", Change::NewChannel(id(), 2)),
            change("+ New category…", Change::NewChannel(id(), 4)),
        ];
        let Some(server) = self.server(guild) else {
            return items;
        };
        for (_, places) in self.sections(server) {
            // Threads aren't the server's to set up.
            let channels = places
                .into_iter()
                .filter(|place| !place.name.starts_with('↳'));
            items.extend(channels.map(|place| {
                let text = place.kind == Kind::Text;
                let page = Page::Channel(place.id, place.name.clone(), text);
                Item::new(place.name, "", Pick::Show(page))
            }));
        }
        items
    }

    pub fn roles_items(&self, guild: &str) -> Vec<Item> {
        let mut items = vec![change("+ New role…", Change::NewRole(guild.into()))];
        for role in self.fetched_roles(guild) {
            let note = match role.id == guild {
                true => "what everyone may do",
                false => "",
            };
            let page = Page::Role(guild.into(), role.id.clone());
            items.push(Item::new(&role.name, note, Pick::Show(page)).coloured(role.color));
        }
        items
    }

    fn fetched_roles(&self, guild: &str) -> &[Role] {
        match &self.roles {
            Some((of, roles)) if of == guild => &roles.roles,
            _ => &[],
        }
    }

    pub fn role_items(&self, guild: &str, id: &str) -> Vec<Item> {
        let mut roles = self.fetched_roles(guild).iter();
        let Some(role) = roles.find(|role| role.id == id) else {
            return vec![Item::heading("This role is gone.")];
        };
        let ids = || (guild.to_owned(), id.to_owned());
        let edit = |edit| Action::Role(guild.into(), id.into(), edit);
        let mark = |on: bool| if on { "☑" } else { "☐" };
        let mut items = vec![Item::heading(&role.name).coloured(role.color)];
        // @everyone has only permissions.
        if id != guild {
            let (of, which) = ids();
            items.push(change("Rename…", Change::RoleName(of, which)));
            let (of, which) = ids();
            let colours = Pick::Show(Page::RoleColours(of, which));
            items.push(Item::new("Colour…", "", colours).coloured(role.color));
            let label = format!("{} List its members apart", mark(role.hoist));
            items.push(Item::new(label, "", Pick::Stay(edit(RoleEdit::Hoist))));
            let label = format!("{} Anyone may mention it", mark(role.mentionable));
            items.push(Item::new(
                label,
                "",
                Pick::Stay(edit(RoleEdit::Mentionable)),
            ));
            let (of, which) = ids();
            let what = format!("Delete the role {}", role.name);
            items.push(sure(
                "Delete…",
                "",
                &what,
                Moderation::DeleteRole(of, which),
            ));
        }
        let community = self.roles.as_ref().is_some_and(|(_, roles)| {
            let mut features = roles.features.iter();
            features.any(|feature| feature == "COMMUNITY")
        });
        for group in &ROLE_PERMISSIONS {
            items.push(Item::heading(group.heading));
            let permissions = group.permissions.iter();
            items.extend(
                permissions
                    .filter(|permission| community || !permission.community)
                    .map(|permission| {
                        let on = role.permissions & (1 << permission.bit) != 0;
                        let label = format!("{} {}", mark(on), permission.title);
                        let action = edit(RoleEdit::Permission(permission.bit));
                        let pick = match permission.warning {
                            Some(_) if !on => {
                                let what = format!("Give {} {}", role.name, permission.title);
                                Pick::Show(Page::Sure(what, Box::new(action)))
                            }
                            _ => Pick::Stay(action),
                        };
                        let note = permission.warning.unwrap_or(permission.description);
                        Item::new(label, note, pick)
                    }),
            );
        }
        items
    }

    /// Changes a role here, and gives what tells Discord.
    pub fn edit_role(&mut self, id: &str, edit: &RoleEdit) -> Option<Value> {
        let (_, roles) = self.roles.as_mut()?;
        let role = roles.roles.iter_mut().find(|role| role.id == id)?;
        let body = match edit {
            RoleEdit::Permission(bit) => {
                role.permissions ^= 1 << bit;
                json!({"permissions": role.permissions.to_string()})
            }
            RoleEdit::Hoist => {
                role.hoist ^= true;
                json!({"hoist": role.hoist})
            }
            RoleEdit::Mentionable => {
                role.mentionable ^= true;
                json!({"mentionable": role.mentionable})
            }
            RoleEdit::Colour(colour) => {
                role.color = *colour;
                colour_body(*colour)
            }
        };
        self.refresh_menu();
        Some(body)
    }

    /// A server's roles but @everyone, the highest first.
    fn roles(&self, guild: &str) -> Vec<(String, String)> {
        let Some(server) = self.server(guild) else {
            return Vec::new();
        };
        let roles = server.role_names.iter().filter(|(id, _)| *id != guild);
        let mut roles: Vec<_> = roles.map(|(id, name)| (id.clone(), name.clone())).collect();
        let place = |id: &String| server.role_positions.get(id).copied().unwrap_or_default();
        roles.sort_by_key(|(id, _)| std::cmp::Reverse(place(id)));
        roles
    }

    /// What a moderator can do to someone in the open server.
    pub fn moderation_items(&self, user: &str, name: &str) -> Vec<Item> {
        let guild = match &self.open {
            Some(open) if open.guild != PRIVATE => open.guild.clone(),
            _ => return Vec::new(),
        };
        let ids = || (guild.clone(), user.to_owned());
        let mut items = vec![{
            let (guild, user) = ids();
            change("Nickname…", Change::Nick(guild, user))
        }];
        for (label, minutes) in [
            ("Time out for 10 minutes", 10),
            ("Time out for an hour", 60),
            ("Time out for a day", 24 * 60),
            ("Time out for a week", 7 * 24 * 60),
            ("End their timeout", 0),
        ] {
            let (guild, user) = ids();
            let action = Action::Moderate(Moderation::TimeOut(guild, user, minutes));
            items.push(Item::new(label, "", Pick::Do(action)));
        }
        let (of, whom) = ids();
        items.push(sure(
            "Kick…",
            "",
            &format!("Kick {name}"),
            Moderation::Kick(of, whom),
        ));
        let (of, whom) = ids();
        items.push(sure(
            "Ban…",
            "what they wrote stays",
            &format!("Ban {name}"),
            Moderation::Ban(of, whom),
        ));
        items.push(Item::heading("Roles"));
        let has = self.held_roles(user);
        for (role, name) in self.roles(&guild) {
            let give = !has.contains(&role);
            let mark = if give { "○" } else { "●" };
            let (guild, user) = ids();
            let action = Action::Moderate(Moderation::Role {
                guild,
                user,
                role,
                give,
            });
            items.push(Item::new(format!("{mark} {name}"), "", Pick::Do(action)));
        }
        items
    }
}

pub fn colour_items(guild: &str, role: &str) -> Vec<Item> {
    let ids = || (guild.to_owned(), role.to_owned());
    let pick = |colour| {
        let (guild, role) = ids();
        Pick::Do(Action::Role(guild, role, RoleEdit::Colour(colour)))
    };
    let (of, which) = ids();
    let mut items = vec![
        change("Type one…", Change::RoleColour(of, which)),
        Item::new("None", "", pick(0)),
    ];
    let colours = ROLE_COLORS.iter();
    items.extend(colours.map(|colour| {
        Item::new(format!("■■■ #{colour:06x}"), "", pick(*colour)).coloured(*colour)
    }));
    items
}

pub fn channel_items(id: &str, name: &str, text: bool) -> Vec<Item> {
    let mut items = vec![change("Rename…", Change::ChannelName(id.into(), text))];
    if text {
        items.push(change("Topic…", Change::Topic(id.into())));
    }
    items.push(sure(
        "Delete…",
        "",
        &format!("Delete {name} and all that's in it"),
        Moderation::DeleteChannel(id.into()),
    ));
    items
}
