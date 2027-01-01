use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};

use gpui::{Context, Window};

use crate::{
    filae::{self, Client, Failure},
    model::PersonId,
    ui::GenealogyApp,
};

impl GenealogyApp {
    pub(super) fn filae_tell(&mut self, text: impl Into<String>, is_error: bool) {
        self.filae.message = Some((text.into(), is_error));
    }

    /// Runs one demand in the background; a second one waits for its end.
    pub(super) fn filae_run<T: Send + 'static>(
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
    pub(super) fn filae_run_tracked<T: Send + 'static>(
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
    pub(in crate::ui) fn filae_shown(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn filae_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn filae_sign_out(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn filae_read(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn filae_link(&mut self, person: PersonId, id: &str, cx: &mut Context<Self>) {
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

    pub(super) fn filae_paste_link(&mut self, cx: &mut Context<Self>) {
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
    /// Retire le lien Filae d'une personne (correction d'un appariement erroné).
    pub(super) fn filae_unlink(&mut self, person: PersonId, cx: &mut Context<Self>) {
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
}
