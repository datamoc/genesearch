//! Filae view: sign-in, one sheet beside the local person, copies on demand.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{
    ClipboardItem, Context, Div, Entity, PathPromptOptions, Window, div, prelude::*, px, rgb,
};
use gpui_component::input::{Input, InputState};

use super::{GenealogyApp, theme};
use crate::{
    connectors::{Site, jobs},
    filae::{self, BatchReport, Change, Client, Failure, Line, Sheet},
    model::{PersonId, Tree},
};

const GENEANET: &str = "https://www.geneanet.org/";

struct Pending {
    line: Line,
    change: Change,
}

/// Ce que vise un envoi de document : le changement en attente (la valeur de
/// l’événement puis le document lié) ou une ligne dont l’événement existe déjà
/// sur Filae (le document seul, lié à cet événement).
#[derive(Clone)]
enum SendTarget {
    Pending,
    Line(Line),
}

pub(super) struct FilaeUi {
    client: Arc<Mutex<Client>>,
    email: Entity<InputState>,
    password: Entity<InputState>,
    signed_in: bool,
    /// The kept session is tried once, when the view is first used.
    resumed: bool,
    busy: Option<&'static str>,
    /// Option « forcer » : ignorer la fenêtre de fraîcheur de 7 jours
    /// (règle de Michel du 31/12/2026) pour les deux synchronisations.
    forcer: bool,
    links: HashMap<PersonId, String>,
    sheet: Option<(PersonId, Sheet)>,
    /// Dernier résumé de synchronisation affiché sous les boutons.
    last_sync: Option<String>,
    /// Progression du lot en cours, ou dernière progression persistée d'un lot
    /// interrompu (rechargée depuis la base à l'ouverture).
    progress: Option<String>,
    /// À quelle carte appartient la progression (« sync » ou « match »).
    progress_owner: Option<&'static str>,
    /// Proposition d'appariements en masse, en attente de validation.
    match_report: Option<filae::matching::MatchReport>,
    pending: Option<Pending>,
    message: Option<(String, bool)>,
}

impl FilaeUi {
    pub fn new(
        database: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<GenealogyApp>,
    ) -> Self {
        let progress = database.and_then(filae::sync::load_progress);
        Self {
            client: Arc::new(Mutex::new(Client::new())),
            email: cx.new(|cx| InputState::new(window, cx).placeholder("Adresse e-mail Filae")),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Mot de passe Filae")
                    .masked(true)
            }),
            signed_in: false,
            resumed: false,
            busy: None,
            forcer: false,
            links: database.map(links).unwrap_or_default(),
            sheet: None,
            last_sync: None,
            progress_owner: progress.is_some().then_some("sync"),
            progress,
            match_report: None,
            pending: None,
            message: None,
        }
    }

    /// Another database, or the same one read again.
    pub fn database_loaded(&mut self, database: &Path) {
        self.links = links(database);
        self.pending = None;
        self.match_report = None;
        self.progress = filae::sync::load_progress(database);
        self.progress_owner = self.progress.is_some().then_some("sync");
    }
}

fn links(database: &Path) -> HashMap<PersonId, String> {
    filae::load_links(database).unwrap_or_default()
}

/// Dossier d'arrivée des documents téléchargés : `travail/sources/filae`
/// à côté de la base, comme les autres sources locales.
fn filae_documents_folder(database: &Path) -> PathBuf {
    filae::sync::documents_folder(database)
}

/// « 1834–1905 », « 1834–? » : les années d'une proposition, pour l'aperçu.
fn years_text(birth: Option<i64>, death: Option<i64>) -> String {
    format!(
        "{}–{}",
        birth.map_or("?".to_string(), |year| year.to_string()),
        death.map_or("?".to_string(), |year| year.to_string())
    )
}

impl GenealogyApp {
    fn filae_tell(&mut self, text: impl Into<String>, is_error: bool) {
        self.filae.message = Some((text.into(), is_error));
    }

    /// Runs one demand in the background; a second one waits for its end.
    fn filae_run<T: Send + 'static>(
        &mut self,
        label: &'static str,
        cx: &mut Context<Self>,
        job: impl FnOnce(&mut Client) -> Result<T, Failure> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.filae.busy.is_some() {
            return;
        }
        self.filae.busy = Some(label);
        self.filae.message = None;
        let client = Arc::clone(&self.filae.client);
        cx.spawn(async move |this, cx| {
            let (result, signed_in) = cx
                .background_executor()
                .spawn(async move {
                    let mut client = client.lock().unwrap_or_else(PoisonError::into_inner);
                    let result = job(&mut client);
                    (result, client.signed_in())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.filae.busy = None;
                app.filae.signed_in = signed_in;
                match result {
                    Ok(value) => done(app, value, cx),
                    Err(error) => app.filae_tell(error.to_string(), true),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Comme `filae_run`, mais le job rapporte sa progression : un sondeur
    /// recopie toutes les 500 ms le dernier texte partagé dans
    /// `filae.progress`, que la carte désignée par `owner` affiche en direct.
    fn filae_run_tracked<T: Send + 'static>(
        &mut self,
        owner: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        job: impl FnOnce(
                &mut Client,
                &mut dyn FnMut(&filae::SyncProgress),
            ) -> Result<T, Failure>
            + Send
            + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.filae.busy.is_some() {
            return;
        }
        self.filae.busy = Some(label);
        self.filae.message = None;
        self.filae.progress_owner = Some(owner);
        let client = Arc::clone(&self.filae.client);
        let live = Arc::new(Mutex::new(String::new()));
        let finished = Arc::new(AtomicBool::new(false));

        let live_job = Arc::clone(&live);
        let finished_job = Arc::clone(&finished);
        cx.spawn(async move |this, cx| {
            let (result, signed_in) = cx
                .background_executor()
                .spawn(async move {
                    let mut client = client.lock().unwrap_or_else(PoisonError::into_inner);
                    let mut report = |p: &filae::SyncProgress| {
                        *live_job.lock().unwrap_or_else(PoisonError::into_inner) = p.display();
                    };
                    let result = job(&mut client, &mut report);
                    finished_job.store(true, Ordering::SeqCst);
                    (result, client.signed_in())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.filae.busy = None;
                app.filae.signed_in = signed_in;
                match result {
                    Ok(value) => done(app, value, cx),
                    Err(error) => app.filae_tell(error.to_string(), true),
                }
                cx.notify();
            });
        })
        .detach();

        let live_poll = Arc::clone(&live);
        let finished_poll = Arc::clone(&finished);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(500))
                    .await;
                if finished_poll.load(Ordering::SeqCst) {
                    break;
                }
                let text = live_poll
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                let keep = this
                    .update(cx, |app, cx| {
                        if app.filae.busy.is_none() {
                            return false;
                        }
                        app.filae.progress = Some(text);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();

        cx.notify();
    }

    /// Opens the session kept by Windows, the first time the view is shown.
    pub(super) fn filae_shown(&mut self, cx: &mut Context<Self>) {
        if self.filae.resumed {
            return;
        }
        self.filae.resumed = true;
        self.filae_run(
            "Reprise de la session…",
            cx,
            |client| client.resume(),
            |_, _, _| {},
        );
    }

    fn filae_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let email = self.filae.email.read(cx).value().to_string();
        let password = self.filae.password.read(cx).value().to_string();
        if email.trim().is_empty() || password.is_empty() {
            self.filae_tell("Saisissez votre adresse et votre mot de passe.", true);
            cx.notify();
            return;
        }
        self.filae
            .password
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.filae_run(
            "Connexion à Filae…",
            cx,
            move |client| client.sign_in(&email, &password),
            |app, (), _| app.filae_tell("Connecté à Filae.", false),
        );
    }

    fn filae_sign_out(&mut self, cx: &mut Context<Self>) {
        self.filae.sheet = None;
        self.filae.pending = None;
        self.filae_run(
            "Déconnexion…",
            cx,
            |client| {
                client.sign_out();
                Ok(())
            },
            |_, (), _| {},
        );
    }

    fn filae_read(&mut self, cx: &mut Context<Self>) {
        let person = self.current_id;
        let Some(id) = self.filae.links.get(&person).cloned() else {
            return;
        };
        self.filae.pending = None;
        self.filae_run(
            "Lecture de la fiche…",
            cx,
            move |client| filae::read_sheet(client, &id),
            move |app, sheet, _| app.filae.sheet = Some((person, sheet)),
        );
    }

    fn filae_link(&mut self, person: PersonId, id: &str, cx: &mut Context<Self>) {
        let Some(database) = self.database_path.clone() else {
            return;
        };
        match filae::save_link(&database, person, id) {
            Ok(()) => {
                self.disk_state = crate::services::disk_state(&database);
                self.filae.links.insert(person, id.to_string());
                self.filae.sheet = self
                    .filae
                    .sheet
                    .take()
                    .filter(|(shown, _)| *shown != person);
                self.filae_tell(format!("Fiche Filae reliée au n° {person}."), false);
            }
            Err(error) => self.filae_tell(format!("{error:#}"), true),
        }
        cx.notify();
    }

    fn filae_paste_link(&mut self, cx: &mut Context<Self>) {
        let id = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .and_then(|text| filae::sheet_id(&text));
        match id {
            Some(id) => self.filae_link(self.current_id, &id, cx),
            None => {
                self.filae_tell(
                    "Copiez d’abord l’adresse de la fiche de cette personne sur Filae.",
                    true,
                );
                cx.notify();
            }
        }
    }

    /// First click: shows what would be sent. Nothing leaves before the second.
    fn filae_prepare(&mut self, line: &Line, cx: &mut Context<Self>) {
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

    fn filae_send(&mut self, cx: &mut Context<Self>) {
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

    fn filae_copy_here(&mut self, line: &Line, window: &mut Window, cx: &mut Context<Self>) {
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

    fn filae_copy_text(&mut self, cx: &mut Context<Self>) {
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
    fn filae_sync_tree(&mut self, cx: &mut Context<Self>) {
        let Some(database) = self.database_path.clone() else {
            return;
        };
        // Garde-fou anti-chevauchement : un job Filae lancé par MCP tourne
        // déjà (un seul worker par site, règle validée avec Michel).
        if jobs().running(Site::Filae).is_some() {
            self.filae_tell(
                "Un job Filae lancé par MCP est en cours : attendez sa fin (filae_job_status) avant de synchroniser ici.",
                true,
            );
            cx.notify();
            return;
        }
        let forcer = self.filae.forcer;
        self.filae_run_tracked(
            "sync",
            "Comparaison des fiches reliées…",
            cx,
            move |client, progress| {
                let mut persist = |p: &filae::SyncProgress| {
                    // Best effort : une écriture de progression ne doit jamais
                    // interrompre un long lot.
                    let _ = filae::sync::save_progress(&database, &p.display());
                    progress(p);
                };
                filae::sync::sync_tree(client, &database, &mut persist, forcer)
                    .map_err(|error| Failure::Other(format!("{error:#}")))
            },
            move |app, report: BatchReport, _| {
                let summary = format!(
                    "{} fiches lues, {} en échec, {} différentes, {} écartées (vie privée), {} récentes ignorées (7 jours).",
                    report.read(),
                    report.failed(),
                    report.differing(),
                    report.skipped,
                    report.recents
                );
                app.filae.last_sync = Some(summary.clone());
                app.filae.progress = None;
                app.filae.progress_owner = None;
                if let Some(database) = &app.database_path {
                    let _ = filae::sync::clear_progress(database);
                    app.disk_state = crate::services::disk_state(database);
                }
                app.filae_tell(summary, false);
            },
        );
    }

    /// Télécharge les documents des fiches reliées, un toutes les 10 secondes.
    fn filae_sync_documents(&mut self, cx: &mut Context<Self>) {
        let Some(database) = self.database_path.clone() else {
            return;
        };
        // Garde-fou anti-chevauchement (voir filae_sync_tree).
        if jobs().running(Site::Filae).is_some() {
            self.filae_tell(
                "Un job Filae lancé par MCP est en cours : attendez sa fin (filae_job_status) avant de synchroniser ici.",
                true,
            );
            cx.notify();
            return;
        }
        let folder = filae_documents_folder(&database);
        let forcer = self.filae.forcer;
        self.filae_run_tracked(
            "sync",
            "Téléchargement des documents (1 toutes les 10 s)…",
            cx,
            move |client, progress| {
                let mut persist = |p: &filae::SyncProgress| {
                    // Best effort : une écriture de progression ne doit jamais
                    // interrompre un long lot.
                    let _ = filae::sync::save_progress(&database, &p.display());
                    progress(p);
                };
                filae::sync::sync_documents(client, &database, &folder, &mut persist, forcer)
                    .map_err(|error| Failure::Other(format!("{error:#}")))
            },
            move |app, report: filae::sync::SyncReport, _| {
                let summary = format!(
                    "{} téléchargés, {} déjà en base, {} sans image, {} personnes écartées, {} récentes ignorées (7 jours), {} échecs.",
                    report.downloaded,
                    report.already,
                    report.sans_image,
                    report.skipped,
                    report.recents,
                    report.failed
                );
                app.filae.last_sync = Some(summary.clone());
                app.filae.progress = None;
                app.filae.progress_owner = None;
                if let Some(database) = &app.database_path {
                    let _ = filae::sync::clear_progress(database);
                    app.disk_state = crate::services::disk_state(database);
                }
                app.filae_tell(summary, report.failed > 0);
            },
        );
    }

    /// Choisit un document local puis l'envoie à Filae.
    /// Énumère les personnes de l'arbre en ligne et propose des liens avec
    /// la base (appariement en masse, scripts/filae-api.md §3.2). Rien
    /// n'est écrit : les propositions attendent la validation de l'utilisateur.
    fn filae_match(&mut self, cx: &mut Context<Self>) {
        let Some(database) = self.database_path.clone() else {
            return;
        };
        self.filae_run_tracked(
            "match",
            "Recherche de liens possibles…",
            cx,
            move |client, progress| {
                let remote =
                    filae::matching::enumerate(client, filae::matching::PAGE_SIZE, progress)?;
                let tree = Tree::load(&database)
                    .map_err(|error| Failure::Other(format!("{error:#}")))?;
                let links = filae::load_links(&database)
                    .map_err(|error| Failure::Other(format!("{error:#}")))?;
                Ok(filae::matching::propose(&tree, &links, &remote))
            },
            move |app, report: filae::matching::MatchReport, _| {
                let summary = format!(
                    "{} propositions (dont {} sûres), {} ambiguës, {} conflits, {} écartées (vie privée), {} déjà reliées.",
                    report.proposals.len(),
                    report.sure(),
                    report.ambiguous,
                    report.conflicts,
                    report.skipped_private,
                    report.already_linked
                );
                app.filae.match_report = Some(report);
                app.filae.progress = None;
                app.filae.progress_owner = None;
                app.filae_tell(summary, false);
            },
        );
    }

    /// Écrit les propositions validées (toutes, ou seulement les « sûres ») :
    /// sauvegarde horodatée de la base d'abord, puis un seul lot transactionnel.
    /// Le clic est l'accord explicite de l'utilisateur pour cette écriture.
    fn filae_link_proposals(&mut self, sure_only: bool, cx: &mut Context<Self>) {
        if self.filae.busy.is_some() {
            return;
        }
        let Some(database) = self.database_path.clone() else {
            return;
        };
        let Some(report) = self.filae.match_report.clone() else {
            return;
        };
        let selected: Vec<(PersonId, String)> = report
            .proposals
            .iter()
            .filter(|proposal| !sure_only || proposal.sure)
            .map(|proposal| (proposal.person, proposal.remote_id.clone()))
            .collect();
        if selected.is_empty() {
            return;
        }
        let stamp = crate::services::now_iso().replace([':', '-'], "");
        let stem = database
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("arbre");
        let destination =
            crate::database_folder(&database).join(format!("{stem}_avant_appariement_{stamp}.db"));
        if let Err(error) = crate::services::backup_database(&database, &destination) {
            self.filae_tell(format!("Sauvegarde impossible, rien n’a été écrit : {error:#}"), true);
            return;
        }
        match filae::save_links(&database, &selected) {
            Ok(written) => {
                let skipped = selected.len() - written;
                let done: std::collections::HashSet<PersonId> =
                    selected.iter().map(|(person, _)| *person).collect();
                if let Some(report) = &mut self.filae.match_report {
                    report.proposals.retain(|proposal| !done.contains(&proposal.person));
                }
                self.filae.links = filae::load_links(&database).unwrap_or_default();
                self.disk_state = crate::services::disk_state(&database);
                self.filae_tell(
                    format!("{written} fiches reliées, {skipped} ignorées (déjà en place ou fiche distante déjà prise)."),
                    skipped > 0,
                );
            }
            Err(error) => self.filae_tell(format!("{error:#}"), true),
        }
        cx.notify();
    }

    /// Retire le lien Filae d'une personne (correction d'un appariement erroné).
    fn filae_unlink(&mut self, person: PersonId, cx: &mut Context<Self>) {
        let Some(database) = self.database_path.clone() else {
            return;
        };
        match filae::delete_link(&database, person) {
            Ok(()) => {
                self.filae.links.remove(&person);
                self.disk_state = crate::services::disk_state(&database);
                self.filae_tell(format!("Lien Filae retiré du n° {person}."), false);
            }
            Err(error) => self.filae_tell(format!("{error:#}"), true),
        }
        cx.notify();
    }

    fn filae_pick_document(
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
    fn filae_send_document(&mut self, path: PathBuf, target: SendTarget, cx: &mut Context<Self>) {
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

    pub(super) fn filae_view(&self, person: PersonId, cx: &mut Context<Self>) -> Div {
        let state = &self.filae;
        let name = self
            .tree
            .person(person)
            .map(|person| person.full_name.clone())
            .unwrap_or_default();
        let link = state.links.get(&person).cloned();
        let status = if let Some(busy) = state.busy {
            busy
        } else if state.signed_in {
            "Connecté."
        } else {
            "Non connecté."
        };
        let sheet = state
            .sheet
            .as_ref()
            .filter(|(shown, _)| *shown == person)
            .map(|(_, sheet)| sheet);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .child(theme::view_header(
                "Filae",
                format!("{name} · {status}"),
                [],
            ))
            .children(state.message.as_ref().map(|(text, is_error)| {
                theme::card()
                    .text_sm()
                    .text_color(rgb(if *is_error {
                        theme::WARNING
                    } else {
                        theme::SUCCESS
                    }))
                    .child(text.clone())
            }))
            .when(!state.signed_in && state.busy.is_none(), |view| {
                view.child(self.filae_sign_in_card(cx))
            })
            .child(self.filae_link_card(person, link, cx))
            .when(state.signed_in, |view| view.child(self.filae_sync_card(cx)))
            .when(state.signed_in, |view| view.child(self.filae_match_card(cx)))
            .children(
                state
                    .pending
                    .as_ref()
                    .map(|pending| filae_pending_card(pending, cx)),
            )
            .children(sheet.map(|sheet| self.filae_lines(person, sheet, cx)))
            .children(sheet.map(|sheet| self.filae_relatives(person, sheet, cx)))
            .child(self.geneanet_card(person, cx))
    }

    fn filae_sign_in_card(&self, cx: &mut Context<Self>) -> Div {
        theme::card()
            .max_w(px(620.))
            .flex()
            .flex_col()
            .gap_3()
            .child(theme::section_title("Connexion"))
            .child(Input::new(&self.filae.email).aria_label("Adresse e-mail Filae"))
            .child(Input::new(&self.filae.password).aria_label("Mot de passe Filae"))
            .child(
                div().flex().child(
                    theme::button("filae-sign-in", "Se connecter", true).on_click(
                        cx.listener(|this, _, window, cx| this.filae_sign_in(window, cx)),
                    ),
                ),
            )
            .child(theme::hint(
                "Le mot de passe part directement chez Filae et n’est jamais gardé. Windows conserve seulement la session.",
            ))
            .child(theme::hint(
                "Les conditions de Filae prévoient un accès par navigateur. Au premier avertissement du site, le connecteur s’arrête.",
            ))
    }

    fn filae_link_card(&self, person: PersonId, link: Option<String>, cx: &mut Context<Self>) -> Div {
        let ready = self.filae.signed_in && self.filae.busy.is_none();
        let linked = link.is_some();
        theme::card()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(div().text_sm().child(if linked {
                "Reliée à sa fiche Filae"
            } else {
                "Pas encore reliée à une fiche Filae"
            }))
            .when(linked && ready, |card| {
                card.child(
                    theme::button("filae-read", "Lire la fiche", true)
                        .on_click(cx.listener(|this, _, _, cx| this.filae_read(cx))),
                )
            })
            .when_some(link, |card, id| {
                card.child(
                    theme::button("filae-open", "Ouvrir dans le navigateur", false).on_click(
                        cx.listener(move |_, _, _, cx| cx.open_url(&filae::sheet_url(&id))),
                    ),
                )
            })
            .when(linked && ready, |card| {
                card.child(
                    theme::button("filae-unlink", "Délier", false)
                        .on_click(cx.listener(move |this, _, _, cx| this.filae_unlink(person, cx))),
                )
            })
            .child(
                theme::button("filae-paste", "Coller l’adresse de la fiche", false)
                    .on_click(cx.listener(|this, _, _, cx| this.filae_paste_link(cx))),
            )
            .when(ready, |card| {
                card.child(
                    theme::button("filae-sign-out", "Se déconnecter", false)
                        .on_click(cx.listener(|this, _, _, cx| this.filae_sign_out(cx))),
                )
            })
    }

    fn filae_sync_card(&self, cx: &mut Context<Self>) -> Div {
        let ready = self.filae.busy.is_none() && self.database_path.is_some();
        theme::card()
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::section_title("Synchronisation"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(ready, |row| {
                        row.child(
                            theme::button("filae-sync-tree", "Comparer les fiches reliées", false)
                                .on_click(cx.listener(|this, _, _, cx| this.filae_sync_tree(cx))),
                        )
                        .child(
                            theme::button("filae-sync-docs", "Télécharger les documents", false)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.filae_sync_documents(cx)),
                                ),
                        )
                        .child(
                            theme::button(
                                "filae-forcer",
                                "Forcer (ignorer les 7 jours)",
                                self.filae.forcer,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.filae.forcer = !this.filae.forcer;
                                cx.notify();
                            })),
                        )
                    }),
            )
            .children(
                self.filae
                    .progress
                    .as_ref()
                    .filter(|_| self.filae.progress_owner == Some("sync"))
                    .map(|text| {
                if self.filae.busy.is_some() {
                    // Lot en cours : la progression vive, rafraîchie par le sondeur.
                    div().text_sm().text_color(rgb(theme::ACCENT)).child(text.clone())
                } else {
                    // Lot interrompu (erreur ou fermeture) : la progression
                    // persistée invite à relancer — les documents déjà traités
                    // sont ignorés par l'unicité.
                    div()
                        .text_sm()
                        .text_color(rgb(theme::WARNING))
                        .child(format!(
                            "Dernière progression (interrompue) : {text} — relancez pour reprendre, les documents déjà traités sont ignorés."
                        ))
                }
            }))
            .children(
                self.filae
                    .last_sync
                    .as_ref()
                    .map(|summary| div().text_sm().child(summary.clone())),
            )
            .child(theme::hint(
                "Les documents sont téléchargés dans travail/sources/filae, à raison d’un toutes les 10 secondes. Une image déjà en base n’est pas retéléchargée ; les personnes nées après 1900 sans décès prouvé (niveau A) ou peut-être vivantes sont écartées.",
            ))
    }

    /// Appariement en masse : énumération de l'arbre en ligne, propositions
    /// de liens validées par l'utilisateur (rien n'est écrit avant son clic).
    fn filae_match_card(&self, cx: &mut Context<Self>) -> Div {
        let ready = self.filae.busy.is_none() && self.database_path.is_some();
        let report = self.filae.match_report.as_ref();
        theme::card()
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::section_title("Appariement avec l’arbre Filae"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(ready, |row| {
                        row.child(
                            theme::button("filae-match", "Rechercher des liens possibles", false)
                                .on_click(cx.listener(|this, _, _, cx| this.filae_match(cx))),
                        )
                    }),
            )
            .children(
                self.filae
                    .progress
                    .as_ref()
                    .filter(|_| self.filae.progress_owner == Some("match"))
                    .map(|text| {
                        div()
                            .text_sm()
                            .text_color(rgb(theme::ACCENT))
                            .child(text.clone())
                    }),
            )
            .children(report.map(|report| {
                let sure = report.sure();
                let total = report.proposals.len();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().child(format!(
                        "{total} propositions (dont {sure} sûres), {} ambiguës, {} conflits (doublons de la base), {} écartées (vie privée), {} déjà reliées.",
                        report.ambiguous,
                        report.conflicts,
                        report.skipped_private,
                        report.already_linked
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .when(ready && sure > 0, |row| {
                                row.child(
                                    theme::button(
                                        "filae-link-sure",
                                        format!("Relier les {sure} sûres"),
                                        false,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.filae_link_proposals(true, cx);
                                    })),
                                )
                            })
                            .when(ready && total > sure, |row| {
                                row.child(
                                    theme::button(
                                        "filae-link-all",
                                        format!("Relier les {total} propositions"),
                                        false,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.filae_link_proposals(false, cx);
                                    })),
                                )
                            })
                            .when(ready, |row| {
                                row.child(
                                    theme::button("filae-match-clear", "Ignorer", false).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.filae.match_report = None;
                                            cx.notify();
                                        }),
                                    ),
                                )
                            }),
                    )
                    .children((total > 0).then(|| {
                        div().text_sm().child(format!(
                            "Aperçu des {} premières propositions (années base / Filae) :",
                            total.min(20)
                        ))
                    }))
                    .children(report.proposals.iter().take(20).map(|proposal| {
                        let local = years_text(
                            proposal.local_years.0.map(i64::from),
                            proposal.local_years.1.map(i64::from),
                        );
                        let remote = years_text(proposal.remote_years.0, proposal.remote_years.1);
                        let hint = proposal.spouse_hint.as_deref().map_or(String::new(), |spouse| {
                            format!(" · conjoint Filae : {spouse}")
                        });
                        div().text_sm().child(format!(
                            "#{} {} ({local}) ↔ {} ({remote}){}{hint}",
                            proposal.person,
                            proposal.local_name,
                            proposal.remote_name,
                            if proposal.sure { " · sûr" } else { "" },
                        ))
                    }))
            }))
            .child(theme::hint(
                "L’énumération lit la liste des personnes de l’arbre en ligne (une requête par seconde) ; les personnes vivantes, privées ou nées après 1900 sans décès déclaré sont écartées aussitôt, jamais stockées (côté base, il faut un décès prouvé niveau A). Seuls les appariements uniques sont proposés. Rien n’est écrit dans la base avant votre clic sur « Relier », avec sauvegarde préalable.",
            ))
    }

    fn filae_lines(&self, person: PersonId, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let idle = self.filae.busy.is_none();
        let rows = filae::compare(&self.tree, person, sheet)
            .into_iter()
            .enumerate()
            .map(|(index, line)| {
                let side = |title: &'static str, text: String| {
                    div()
                        .flex_1()
                        .min_w(px(200.))
                        .child(theme::overline(title))
                        .child(div().text_sm().child(text))
                };
                let local = line.local.as_ref().map_or("—".to_string(), |event| {
                    filae::words(&event.date, &event.place)
                });
                let remote = line.remote.as_ref().map_or("—".to_string(), |event| {
                    filae::words(&event.date, &event.place)
                });
                let differs = !line.agrees();
                let (to_site, to_base, to_doc) = (line.clone(), line.clone(), line.clone());
                theme::card()
                    .p_3()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .child(div().w(px(90.)).text_sm().child(line.kind))
                    .child(side("BASE", local))
                    .child(side("FILAE", remote))
                    .when(!differs, |row| {
                        row.child(theme::pill("identique", rgb(theme::SUCCESS)))
                    })
                    .when(differs && idle && line.local.is_some(), |row| {
                        row.child(
                            theme::button(format!("filae-send-{index}"), "Base → Filae", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.filae_prepare(&to_site, cx);
                                })),
                        )
                    })
                    .when(differs && idle && line.remote.is_some(), |row| {
                        row.child(
                            theme::button(format!("filae-take-{index}"), "Filae → base", false)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.filae_copy_here(&to_base, window, cx);
                                })),
                        )
                    })
                    .when(idle && line.remote.is_some(), |row| {
                        row.child(
                            theme::button(format!("filae-doc-{index}"), "Document → Filae", false)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.filae_pick_document(
                                        window,
                                        cx,
                                        SendTarget::Line(to_doc.clone()),
                                    );
                                })),
                        )
                    })
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::section_title(format!(
                "Fiche Filae de {}",
                sheet.name
            )))
            .children(rows)
            .child(theme::hint(
                "Chaque copie est notée au journal avec l’ancienne valeur. Une valeur venue de Filae entre au niveau B : un arbre n’est pas un acte.",
            ))
    }

    fn filae_relatives(&self, person: PersonId, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let rows = sheet
            .relatives
            .iter()
            .map(|relative| {
                let linked = self
                    .filae
                    .links
                    .iter()
                    .find(|(_, id)| **id == relative.id)
                    .map(|(id, _)| *id);
                let proposed = filae::matching_relative(&self.tree, person, relative)
                    .filter(|other| linked.is_none() && !self.filae.links.contains_key(other));
                let year = |year: Option<i32>| year.map_or("?".to_string(), |y| y.to_string());
                let id = relative.id.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_sm()
                    .child(format!(
                        "{} ({} – {})",
                        relative.name,
                        year(relative.birth),
                        year(relative.death)
                    ))
                    .when_some(linked, |row, other| {
                        row.child(
                            theme::button(
                                format!("filae-go-{}", relative.id),
                                format!("n° {other}"),
                                false,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.select_person(other, window, cx),
                            )),
                        )
                    })
                    .when_some(proposed, |row, other| {
                        row.child(
                            theme::button(
                                format!("filae-link-{}", relative.id),
                                format!("Relier au n° {other}"),
                                false,
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.filae_link(other, &id, cx)),
                            ),
                        )
                    })
            })
            .collect::<Vec<_>>();
        theme::card()
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::section_title("Proches sur Filae"))
            .children(rows)
    }

    fn geneanet_card(&self, person: PersonId, cx: &mut Context<Self>) -> Div {
        let shareable = filae::may_be_sent(&self.tree, person);
        theme::card()
            .flex()
            .flex_col()
            .gap_2()
            .child(theme::section_title("Geneanet"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .when(shareable, |row| {
                        row.child(
                            theme::button("geneanet-copy", "Copier la fiche", false)
                                .on_click(cx.listener(|this, _, _, cx| this.filae_copy_text(cx))),
                        )
                    })
                    .child(
                        theme::button("geneanet-open", "Ouvrir Geneanet", false)
                            .on_click(cx.listener(|_, _, _, cx| cx.open_url(GENEANET))),
                    ),
            )
            .child(theme::hint(
                "Geneanet réserve ses arbres aux navigateurs, par un contrôle anti-robot : l’échange passe par le presse-papiers, ou par Fichier › Importer un GEDCOM.",
            ))
    }
}

fn filae_pending_card(pending: &Pending, cx: &mut Context<GenealogyApp>) -> Div {
    theme::card()
        .border_color(rgb(theme::HIGHLIGHT))
        .flex()
        .flex_col()
        .gap_2()
        .child(theme::section_title(format!(
            "Modifier Filae : {}",
            pending.line.kind
        )))
        .child(
            div()
                .text_sm()
                .child(format!("Avant : {}", pending.change.before)),
        )
        .child(
            div()
                .text_sm()
                .child(format!("Après : {}", pending.change.after)),
        )
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    theme::button("filae-confirm", "Envoyer à Filae", true)
                        .on_click(cx.listener(|this, _, _, cx| this.filae_send(cx))),
                )
                .child(
                    theme::button("filae-confirm-doc", "Envoyer avec un document…", false)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.filae_pick_document(window, cx, SendTarget::Pending);
                        })),
                )
                .child(
                    theme::button("filae-cancel", "Annuler", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.filae.pending = None;
                            cx.notify();
                        },
                    )),
                ),
        )
}
