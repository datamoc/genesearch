//! Embarque l'icône de l'application (arbre schématisé en 10 segments,
//! `assets/logo.ico`) dans les ressources de l'exécutable Windows : barre de
//! titre, barre des tâches et explorateur affichent alors le logo au lieu de
//! l'icône Rust par défaut. Régénérer l'icône : `python scripts/generer_logo_arbre.py`.

fn main() {
    embed_resource::compile("assets/logo.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
