//! Lays a job folder's plan out and prints what the review looks at: the
//! pauses between pieces of speech, the captions' time on screen and the
//! warnings. `cargo run --example linea -- <job folder> [agil]`.

use std::path::PathBuf;

use montaje::entrada::Ritmo;
use montaje::{Receta, Trabajo, linea_final, revision};

fn main() {
    let mut args = std::env::args().skip(1);
    let carpeta = PathBuf::from(args.next().expect("job folder"));
    let receta = Receta {
        ritmo: if args.next().as_deref() == Some("agil") { Ritmo::Agil } else { Ritmo::Natural },
        ..Receta::default()
    };
    let trabajo = Trabajo::leer(&carpeta).expect("job");
    let (trabajo, linea) = linea_final(trabajo, &receta, false).expect("timeline");
    println!("duracion_voz {:.2}", linea.duracion_voz);
    for t in &linea.trozos {
        let plano = if trabajo.plan.tomas[t.toma].es_plano() { " plano" } else { "" };
        println!("trozo toma {:2} {} src {:.2}-{:.2} t {:.2}{plano}", t.toma, t.clip, t.ini, t.fin, t.t);
    }
    for r in &linea.recursos {
        println!("recurso {} t {:.2} dur {:.2} src {:.2}", r.clip, r.t, r.dur, r.desde);
    }
    for s in &linea.subtitulos {
        println!("sub {:2} {:5.2}-{:5.2} visible {:.2} {:7} «{}»", s.indice, s.ini, s.fin, s.visible(), s.estilo, s.texto);
    }
    for a in revision::revisar(&trabajo, &linea) {
        println!("aviso {:?}: {}", a.tipo, a.texto);
    }
}
