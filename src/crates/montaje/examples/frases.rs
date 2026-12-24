// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! What is said in an analysed job, sentence by sentence, as the AI gets
//! it to choose the voice from. No AI is asked.
//!
//! ```text
//! cargo run -p montaje --example frases -- <job>
//! ```

use montaje::entrada::Analisis;
use montaje::frases::{Frase, frases};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let trabajo = std::env::args().nth(1).ok_or("frases <job>")?;
    let texto = std::fs::read_to_string(std::path::Path::new(&trabajo).join("analisis.json"))?;
    let analisis: Analisis = serde_json::from_str(&texto)?;
    let todas: Vec<Frase> = analisis.clips.iter().flat_map(frases).collect();
    for frase in &todas {
        let iguales: Vec<String> = todas.iter().filter(|f| *f != frase && f.repite(frase)).map(Frase::id).collect();
        println!(
            "{}\t{:.1} s\t{}{}{}",
            frase.id(),
            frase.duracion(),
            if frase.a_medias { "[¿cortada?] " } else { "" },
            if iguales.is_empty() { String::new() } else { format!("[= {}] ", iguales.join(", ")) },
            frase.texto()
        );
    }
    Ok(())
}
