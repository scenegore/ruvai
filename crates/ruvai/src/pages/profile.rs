use crate::app::{App, Route};
use crate::rt::{Remote, Task};
use crate::widgets::{self, card, muted, section, small};
use egui::{RichText, Ui, Vec2};
use ruvai_core::api::social::{self, Friend, FriendAction, Presence, Profile, ProfileExtras};
use ruvai_core::instances::LaunchRequest;

#[derive(Default)]
pub struct State {
    id: u64,
    profile: Remote<Profile>,
    extras: Remote<ProfileExtras>,
    friends: Remote<Vec<Friend>>,
    tab: usize,
    action: Option<Task<()>>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui, user_id: u64) {
    let ctx = ui.ctx().clone();
    if st.id != user_id {
        *st = State { id: user_id, ..Default::default() };
    }
    st.profile.poll();
    st.extras.poll();
    st.friends.poll();
    if let Some(t) = &mut st.action {
        if let Some(r) = t.take() {
            st.action = None;
            match r {
                Ok(()) => app.toast("success", "Friend request sent", ""),
                Err(e) => app.toast("error", "Friends", e),
            }
        }
    }
    st.profile.ensure(&ctx, || social::profile(user_id));
    st.extras.ensure(&ctx, || social::profile_extras(user_id));
    let Some(p) = st.profile.data.clone() else {
        match st.profile.error.clone() {
            Some(e) => {
                if widgets::error(ui, &e) {
                    st.profile.load(&ctx, social::profile(user_id));
                }
            }
            None => widgets::loading(ui),
        }
        return;
    };
    ui.horizontal(|ui| {
        widgets::image(ui, p.avatar.as_deref(), Vec2::splat(180.0), 16);
        ui.vertical(|ui| {
            widgets::heading(ui, &format!("{}{}", p.display_name, if p.verified { " ✔" } else { "" }));
            muted(ui, format!("@{}  ·  joined {}", p.username, widgets::date(&p.created)));
            if p.banned {
                ui.label(RichText::new("Banned").color(egui::Color32::from_rgb(255, 100, 100)));
            }
            ui.horizontal(|ui| {
                widgets::dot(ui, widgets::presence_color(p.info.presence));
                let loc = if p.info.presence == Presence::InGame && !p.info.last_location.is_empty() {
                    format!("Playing {}", p.info.last_location)
                } else {
                    p.info.presence.label().into()
                };
                ui.label(loc);
            });
            ui.horizontal(|ui| {
                small(ui, format!("{} friends", widgets::commas(p.friends as i64)));
                small(ui, format!("{} followers", widgets::num(p.followers as i64)));
                small(ui, format!("{} following", widgets::num(p.following as i64)));
                if let Some(Some(m)) = st.extras.data.as_ref().map(|e| e.mutual_friends) {
                    small(ui, format!("{m} mutual"));
                }
            });
            if !p.previous_names.is_empty() {
                small(ui, format!("Previously: {}", p.previous_names.join(", ")));
            }
            ui.horizontal(|ui| {
                if p.info.presence == Presence::InGame {
                    if let Some(uid) = app.active_id() {
                        if widgets::primary(ui, "Join").clicked() {
                            let req = match (p.info.place_id, &p.info.game_id) {
                                (Some(place), Some(job)) => LaunchRequest { user_id: uid, target: place.to_string(), job_id: Some(job.clone()), ..Default::default() },
                                _ => LaunchRequest { user_id: uid, follow_user_id: Some(user_id), ..Default::default() },
                            };
                            app.launch(req);
                        }
                    }
                }
                if !p.is_friend && Some(user_id) != app.active_id() && ui.button("Add friend").clicked() {
                    st.action = Some(Task::spawn(&ctx, social::friend_action(FriendAction::Request, user_id)));
                }
                if ui.button("Trade").clicked() {
                    app.pages.trades.compose_with(user_id, p.username.clone());
                    app.open(Route::Trades);
                }
                if ui.button("Open on roblox.com").clicked() {
                    let _ = open::that(format!("https://www.roblox.com/users/{user_id}/profile"));
                }
            });
        });
    });
    if !p.description.is_empty() {
        card(ui, |ui| {
            ui.label(&p.description);
        });
    }
    ui.horizontal(|ui| {
        for (i, t) in ["Overview", "Friends"].iter().enumerate() {
            if ui.selectable_label(st.tab == i, *t).clicked() {
                st.tab = i;
            }
        }
    });
    ui.separator();
    if st.tab == 1 {
        st.friends.ensure(&ctx, || social::friends_of(user_id));
        match (&st.friends.data, &st.friends.error) {
            (Some(list), _) => {
                for f in list.clone() {
                    ui.horizontal(|ui| {
                        widgets::avatar(ui, f.headshot.as_deref(), 28.0);
                        widgets::dot(ui, widgets::presence_color(f.info.presence));
                        if ui.link(&f.display_name).clicked() {
                            app.open(Route::Profile(f.user_id));
                        }
                        muted(ui, format!("@{}", f.username));
                        if f.mutual {
                            small(ui, "mutual");
                        }
                    });
                }
            }
            (_, Some(e)) => muted(ui, e),
            _ => widgets::loading(ui),
        }
        return;
    }
    if let Some(x) = st.extras.data.clone() {
        if let Some((n, rap, value)) = x.limiteds {
            ui.horizontal(|ui| {
                widgets::stat(ui, "Limiteds", n.to_string());
                widgets::stat(ui, "RAP", widgets::commas(rap));
                widgets::stat(ui, "Value", widgets::commas(value));
            });
        }
        if !x.wearing.is_empty() {
            section(ui, "Wearing");
            ui.horizontal_wrapped(|ui| {
                for w in &x.wearing {
                    widgets::image(ui, w.thumbnail.as_deref(), Vec2::splat(64.0), 8).on_hover_text(&w.name);
                }
            });
        }
        if !x.favorites.is_empty() {
            section(ui, "Favorite games");
            let (o, pl) = widgets::game_row(ui, "favs", &x.favorites);
            if let Some(g) = o {
                app.open(Route::Game(g.universe_id));
            }
            if let Some(g) = pl {
                app.play(g.place_id, None);
            }
        }
    }
    if !p.games.is_empty() {
        section(ui, "Creations");
        let (o, pl) = widgets::game_row(ui, "made", &p.games);
        if let Some(g) = o {
            app.open(Route::Game(g.universe_id));
        }
        if let Some(g) = pl {
            app.play(g.place_id, None);
        }
    }
    if !p.groups.is_empty() {
        section(ui, "Communities");
        ui.horizontal_wrapped(|ui| {
            for g in &p.groups {
                if widgets::image(ui, g.icon.as_deref(), Vec2::splat(56.0), 10).on_hover_text(format!("{} · {}", g.name, g.role)).clicked() {
                    app.open(Route::Community(g.id));
                }
            }
        });
    }
}
