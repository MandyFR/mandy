//! `make-pipelines <pipeline-recipes.bin> <render.pipelines> [<render.pack>]`: makes the engine's list of pipelines out of the one Mandy ships. With a
//! pack it also says how many of their programs that lacks.
use std::path::PathBuf;
use std::process::ExitCode;

use leonida_native_recipes::{lacking, make};

fn main() -> ExitCode {
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let (recipes, list, pack) = match &*files {
        [recipes, list] => (recipes, list, None),
        [recipes, list, pack] => (recipes, list, Some(pack)),
        _ => {
            eprintln!("make-pipelines <pipeline-recipes.bin> <render.pipelines> [<render.pack>]");
            return ExitCode::from(2);
        }
    };
    let made = make(recipes, list).and_then(|(turned, new)| {
        println!("{}: {turned}{}", list.display(), if new { "" } else { ", as it was" });
        let Some(pack) = pack else { return Ok(()) };
        let bytes = std::fs::read(list).map_err(|e| format!("{}: {e}", list.display()))?;
        let l = lacking(&bytes, pack)?;
        println!("{} has all but {} of the {} programs; {} pipelines cannot be made without those", pack.display(), l.without, l.programs, l.pipelines);
        Ok(())
    });
    match made {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}
