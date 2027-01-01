use std::path::PathBuf;

use gpui::{ClipboardItem, Context, PathPromptOptions, Window};

use super::{Pending, SendTarget};
use crate::{
    filae::{self, Failure, Line},
    model::Tree,
    ui::GenealogyApp,
};

impl GenealogyApp {
    /// First click: shows what would be sent. Nothing leaves before the second.
    pub(super) fn filae_prepare(&mut self, line: &Line, cx: &mut Context<Self>) {
        let Some((person, sheet)) = &self.filae.sheet else {
            return;
        };
        let prepared = if filae::may_be_sent(&self.tree, *person) {
            filae::prepare_change(sheet, line)
        } else {
            Err(anyhow::anyhow!(
                "Cette personne est née après 1900 sans décès prouvé (niveau A) ou peut être vivante : rien n’est envoyé à Filae."
            ))
        };
        match prepared {
            Ok(change) => {
                self.filae.message = None;
                self.filae.pending = Some(Pending {
                    line: line.clone(),
                    change,
                });
            }
            Err(error) => self.filae_tell(format!("{error:#}"), true),
        }
        cx.notify();
    }

    pub(super) fn filae_send(&mut self, cx: &mut Context<Self>) {
        let (Some((person, sheet)), Some(pending)) = (&self.filae.sheet, self.filae.pending.take())
        else {
            return;
        };
        let (person, id) = (*person, sheet.id.clone());
        let change = pending.change;
        self.filae_run(
            "Envoi à Filae…",
            cx,
            move |client| {
                filae::write_event(client, &change)?;
                // Read again: the site has the last word on what it kept.
                let sheet = filae::read_sheet(client, &id);
                Ok((change, sheet))
            },
            move |app, (change, sheet), _| {
                let logged = app.database_path.clone().map(|database| {
                    let result = filae::log_change(&database, person, pending.line.kind, &change);
                    app.disk_state = crate::services::disk_state(&database);
                    result
                });
                match sheet {
                    Ok(sheet) => {
                        let kept = sheet.events.iter().any(|event| {
                            event.kind == pending.line.kind
                                && filae::words(&event.date, &event.place) == change.after
                        });
                        app.filae.sheet = Some((person, sheet));
                        if kept {
                            app.filae_tell(
                                format!("Filae a enregistré : {}.", change.after),
                                false,
                            );
                        } else {
                            app.filae_tell(
                                "Envoyé, mais Filae affiche autre chose : vérifiez la fiche.",
                                true,
                            );
                        }
                    }
                    Err(error) => {
                        app.filae.sheet = None;
                        app.filae_tell(format!("Envoyé, mais relecture impossible. {error}"), true);
                    }
                }
                if let Some(Err(error)) = logged {
                    app.filae_tell(
                        format!("Envoyé à Filae, mais pas noté au journal : {error:#}"),
                        true,
                    );
                }
            },
        );
    }

    pub(super) fn filae_copy_here(&mut self, line: &Line, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(database), Some((person, sheet))) = (&self.database_path, &self.filae.sheet)
        else {
            return;
        };
        match filae::copy_to_database(database, *person, sheet, line) {
            Ok(()) => {
                self.reload_database(window, cx);
                self.status_message = None;
                self.filae_tell("Copié dans la base, au niveau B.", false);
            }
            Err(error) => self.filae_tell(format!("{error:#}"), true),
        }
        cx.notify();
    }

    pub(super) fn filae_copy_text(&mut self, cx: &mut Context<Self>) {
        let id = self.current_id;
        let Some(person) = self.tree.person(id) else {
            return;
        };
        let mut lines = vec![person.full_name.clone()];
        lines.extend(self.tree.events(id).iter().map(|event| {
            format!(
                "{} : {}",
                event.kind,
                filae::words(
                    event.date.as_deref().unwrap_or_default(),
                    event.place.as_deref().unwrap_or_default()
                )
            )
        }));
        cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
        self.filae_tell("Fiche copiée : collez-la dans Geneanet.", false);
        cx.notify();
    }

    /// Compare toutes les fiches reliées avec la base ; rien n'est écrit sur Filae.
    /// Choisit un document local puis l'envoie à Filae.
    pub(super) fn filae_pick_document(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        target: SendTarget,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choisir le document à envoyer à Filae".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |app, _, cx| {
                app.filae_send_document(path, target, cx);
            });
        })
        .detach();
    }

    /// Envoie le document choisi : avec la valeur de l'événement quand un
    /// changement est en attente, seul lié à l'événement distant sinon.
    pub(super) fn filae_send_document(&mut self, path: PathBuf, target: SendTarget, cx: &mut Context<Self>) {
        let Some(database) = self.database_path.clone() else {
            return;
        };
        let person = self.current_id;
        let Some(remote_id) = self.filae.links.get(&person).cloned() else {
            return;
        };
        match target {
            SendTarget::Pending => {
                let Some(pending) = self.filae.pending.take() else {
                    return;
                };
                let line = pending.line.clone();
                self.filae_run(
                    "Envoi de l’événement et du document…",
                    cx,
                    move |client| {
                        let tree = Tree::load(&database)
                            .map_err(|error| Failure::Other(format!("{error:#}")))?;
                        filae::sync::send_event_and_document(
                            client, &database, &tree, person, &remote_id, &line, &path,
                        )
                        .map_err(|error| Failure::Other(format!("{error:#}")))
                    },
                    move |app, answer, cx| {
                        let input = answer["items"][0]["inputId"].as_str().unwrap_or("?");
                        if let Some(database) = &app.database_path {
                            app.disk_state = crate::services::disk_state(database);
                        }
                        app.filae_tell(
                            format!("Événement et document envoyés (média {input})."),
                            false,
                        );
                        // Relit la fiche : Filae a le dernier mot.
                        app.filae_read(cx);
                    },
                );
            }
            SendTarget::Line(line) => {
                let event_id = line.remote.as_ref().and_then(|event| event.event_id());
                self.filae_run(
                    "Envoi du document…",
                    cx,
                    move |client| {
                        let tree = Tree::load(&database)
                            .map_err(|error| Failure::Other(format!("{error:#}")))?;
                        filae::sync::send_document(
                            client,
                            &database,
                            &tree,
                            person,
                            &remote_id,
                            &path,
                            event_id,
                            false,
                        )
                        .map_err(|error| Failure::Other(format!("{error:#}")))
                    },
                    move |app, answer, _| {
                        let input = answer["items"][0]["inputId"].as_str().unwrap_or("?");
                        if let Some(database) = &app.database_path {
                            app.disk_state = crate::services::disk_state(database);
                        }
                        app.filae_tell(format!("Document envoyé (média {input})."), false);
                    },
                );
            }
        }
    }
}
