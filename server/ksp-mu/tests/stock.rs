//! The reader against a real KSP install: every `.mu` under `Squad` and
//! `SquadExpansion`.
//!
//! The install is `$KSP_GAMEDATA`, or `game/GameData` at the repository
//! root. With neither present (CI) the tests pass without checking
//! anything, and say so.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ksp_mu::{read, ColliderShape, Mesh, Model};

fn gamedata() -> Option<PathBuf> {
    let dir = match std::env::var_os("KSP_GAMEDATA") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game/GameData"),
    };
    if dir.is_dir() {
        Some(dir)
    } else {
        eprintln!(
            "no KSP install at {}: stock-file tests skipped",
            dir.display()
        );
        None
    }
}

fn mu_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            mu_files(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("mu"))
        {
            out.push(path);
        }
    }
}

/// Every model under `GameData/<top>`, read.
fn models(gamedata: &Path, top: &str) -> Vec<(PathBuf, Model)> {
    let mut files = Vec::new();
    mu_files(&gamedata.join(top), &mut files);
    let mut failures = Vec::new();
    let mut models = Vec::new();
    for path in files {
        let bytes = std::fs::read(&path).expect("reading a model file");
        match read(&bytes) {
            Ok(model) => models.push((path, model)),
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }
    assert!(
        failures.is_empty(),
        "{} files under {top} do not read:\n{}",
        failures.len(),
        failures.join("\n")
    );
    models
}

/// Every mesh of a model: filters, skinned renderers and mesh colliders.
fn meshes(model: &Model) -> impl Iterator<Item = &Mesh> {
    model.objects.iter().flat_map(|o| {
        o.mesh
            .iter()
            .chain(o.skinned.iter().map(|s| &s.mesh))
            .chain(o.colliders.iter().filter_map(|c| match &c.shape {
                ColliderShape::Mesh(m) => Some(m),
                _ => None,
            }))
    })
}

#[test]
fn every_stock_model_reads() {
    let Some(dir) = gamedata() else { return };
    let mut versions = BTreeSet::new();
    let mut largest: Option<(usize, PathBuf)> = None;
    for top in ["Squad", "SquadExpansion"] {
        let models = models(&dir, top);
        println!("{top}: {} model files read", models.len());
        assert!(!models.is_empty(), "no .mu files under {top}");
        for (path, model) in &models {
            versions.insert(model.version);
            let triangles: usize = meshes(model).map(|m| m.triangles.len()).sum();
            if largest.as_ref().is_none_or(|(n, _)| triangles > *n) {
                largest = Some((triangles, path.clone()));
            }
        }
    }
    println!("versions seen: {versions:?}");
    if let Some((n, path)) = largest {
        println!(
            "largest: {n} triangles over all meshes and colliders, {}",
            path.display()
        );
    }
}

#[test]
fn every_stock_mesh_index_is_in_range() {
    let Some(dir) = gamedata() else { return };
    for top in ["Squad", "SquadExpansion"] {
        for (path, model) in models(&dir, top) {
            for mesh in meshes(&model) {
                let n = mesh.vertices.len() as u32;
                assert!(
                    mesh.triangles.iter().flatten().all(|&i| i < n),
                    "{}: a triangle index past {n} vertices",
                    path.display()
                );
            }
        }
    }
}
