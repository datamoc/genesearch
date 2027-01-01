//! Fichiers qu'un agent peut faire envoyer à Filae : images ou PDF rangés
//! dans `travail/`, à côté de la base, et rien d'autre sur le poste.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

const LONGUEUR_MAX: usize = 500;

/// Signature binaire attendue pour une extension admise.
fn signature(chemin: &Path) -> Option<&'static [u8]> {
    match chemin.extension()?.to_str()?.to_lowercase().as_str() {
        "jpg" | "jpeg" => Some(b"\xff\xd8\xff"),
        "png" => Some(b"\x89PNG\r\n\x1a\n"),
        "pdf" => Some(b"%PDF-"),
        _ => None,
    }
}

/// Contrôle du texte seul, sans toucher au disque : un chemin réseau ferait
/// déjà sortir une connexion du poste s'il était ouvert.
pub fn verifier_syntaxe(brut: &str) -> Result<String> {
    let chemin = brut.trim();
    if chemin.is_empty() || chemin.chars().count() > LONGUEUR_MAX {
        bail!("paramètre fichier vide ou trop long (max {LONGUEUR_MAX} caractères)");
    }
    ensure!(
        !chemin.replace('/', "\\").starts_with("\\\\"),
        "paramètre fichier : chemins réseau et périphériques refusés"
    );
    ensure!(
        chemin.char_indices().all(|(i, c)| c != ':' || i == 1),
        "paramètre fichier : caractère « : » inattendu"
    );
    ensure!(
        signature(Path::new(chemin)).is_some(),
        "paramètre fichier : jpg, png ou pdf attendu"
    );
    Ok(chemin.to_string())
}

/// Chemin réel du fichier, s'il est dans `travail/` (liens résolus) et si son
/// contenu correspond à son extension. Un chemin relatif part du dossier de la
/// base. À appeler une fois le droit de l'agent vérifié.
pub fn resoudre(db_path: &Path, fichier: &str) -> Result<PathBuf> {
    let fichier = verifier_syntaxe(fichier)?;
    let dossier = crate::database_folder(db_path);
    let racine = dossier
        .join("travail")
        .canonicalize()
        .context("dossier travail/ introuvable à côté de la base")?;
    let reel = dossier
        .join(&fichier)
        .canonicalize()
        .with_context(|| format!("fichier introuvable : {fichier}"))?;
    ensure!(
        reel.starts_with(&racine) && reel.is_file(),
        "fichier refusé : seuls les fichiers de travail/ peuvent être envoyés"
    );
    let attendue = signature(&reel).context("fichier refusé : jpg, png ou pdf attendu")?;
    let mut debut = Vec::new();
    std::fs::File::open(&reel)
        .and_then(|f| f.take(attendue.len() as u64).read_to_end(&mut debut))
        .with_context(|| format!("lecture de {fichier}"))?;
    ensure!(
        debut == attendue,
        "fichier refusé : son contenu ne correspond pas à son extension"
    );
    Ok(reel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntaxe_refuse_reseau_peripheriques_et_autres_types() {
        for refuse in [
            "",
            "\\\\serveur\\partage\\a.jpg",
            "//serveur/partage/a.jpg",
            "\\/serveur/a.jpg",
            "\\\\?\\C:\\a.jpg",
            "\\\\.\\pipe\\a.jpg",
            "travail/a.txt:b.jpg",
            "arbre.db",
            "travail/cle",
        ] {
            assert!(verifier_syntaxe(refuse).is_err(), "{refuse}");
        }
        assert!(verifier_syntaxe(" C:/base/travail/acte.JPG ").is_ok());
        assert!(verifier_syntaxe("travail/acte.pdf").is_ok());
    }

    #[test]
    fn resoudre_limite_a_travail_et_verifie_le_contenu() {
        let dossier =
            std::env::temp_dir().join(format!("arbre-fichier-preuve-{}", std::process::id()));
        std::fs::create_dir_all(dossier.join("travail")).unwrap();
        let base = dossier.join("arbre.db");
        let jpeg = b"\xff\xd8\xff\xe0image";
        std::fs::write(dossier.join("travail/acte.jpg"), jpeg).unwrap();
        std::fs::write(dossier.join("travail/faux.jpg"), b"mot de passe").unwrap();
        std::fs::write(dossier.join("dehors.jpg"), jpeg).unwrap();

        let absolu = dossier.join("travail/acte.jpg");
        assert!(resoudre(&base, "travail/acte.jpg").is_ok());
        assert!(resoudre(&base, absolu.to_str().unwrap()).is_ok());
        assert!(resoudre(&base, "travail/faux.jpg").is_err());
        assert!(resoudre(&base, "travail/absent.jpg").is_err());
        assert!(resoudre(&base, "travail/../dehors.jpg").is_err());
        assert!(resoudre(&base, dossier.join("dehors.jpg").to_str().unwrap()).is_err());
        let _ = std::fs::remove_dir_all(&dossier);
    }
}
