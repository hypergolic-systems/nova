//! The planets: a file each, and this list of them.
//! How to add one: `ADDING_A_PLANET.md`.

use crate::sample::Planet;

pub(crate) mod mohole;
mod path;

macro_rules! planets {
    ($($name:ident,)*) => {
        $(pub mod $name;)*
        pub fn all() -> Vec<Planet> {
            vec![$($name::$name()),*]
        }
    };
}
// `x` is the file x.rs, and in it `pub fn x() -> Planet`. In any order: branches
// that each add lines here merge by keeping both (.gitattributes).
planets! {
    kerbin,
    mun,
    duna,
    moho,
    ike,
    dres,
    minmus,
    gilly,
    bop,
    pol,
    vall,
    tylo,
    eeloo,
    eve,
    laythe,
}

pub fn by_name(name: &str) -> Option<Planet> {
    all().into_iter().find(|p| p.name.eq_ignore_ascii_case(name))
}
