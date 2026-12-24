// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Komunikia

//! Komunta's "Guion de montaje" pane: the plan of a montage project, as a
//! script to edit, and "Crear versión con mis cambios".
//!
//! A project montaged with AI carries `montaje.json`, which names the
//! engine's job; the plan is read from there when the project opens. A
//! project without one shows the offer to montage it, and a run under way
//! shows its progress (both [`crate::panes::montaje`]'s).
//! Edits change the plan in memory ([`PlanCrudo`]) and the script is
//! rebuilt from it, so what the pane shows is always what would be laid
//! out. Applying writes the plan back to the job, as a new version, lays it
//! out on a worker, and adds the result to the project as new timelines -
//! the timelines already there, hand edits and all, stay as they are.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use concat_host::projects;
use concat_project::Project;
use montaje::avance::Parada;
use montaje::entrada::Plan;
use montaje::guion::{self, Tipo};
use montaje::llavero::{self, LlaveroSistema};
use montaje::plan::Repaso;
use montaje::revision::{self, Aviso};
use montaje::{Encargo, Guion, PlanCrudo, Trabajo};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::i18n::{t, tf};
use crate::panes::{Msg, montaje_textos};
use crate::studio::Studio;
use crate::ui::{
    App, GuionBlockData, GuionChipData, GuionPanel, GuionRowData, GuionWarningData, GuionWordData,
};

pub(crate) mod asistente;

/// Everything that can happen to the script.
#[derive(Debug)]
pub enum GuionMsg {
    /// The pane is about this many characters wide.
    Resized(i32),
    /// A word of a take cut, or put back: the take, the word.
    WordToggled(i32, i32),
    TakeRemoved(i32),
    /// A take moved up (-1) or down (1).
    TakeMoved(i32, i32),
    /// A caption's words, as typed, by its index in the plan.
    CaptionEdited(i32, String),
    CaptionRemoved(i32),
    ResourceRemoved(i32),
    /// Back to the plan as it was last applied.
    Revert,
    Apply,
    /// The guide: next step, the one before, closed (seen), or opened again
    /// from its first step.
    GuideNext,
    GuideBack,
    GuideClose,
    GuideOpen,
    /// The plan laid out on its own, ready to add to the project.
    Prepared(Result<Project, String>),
    /// "Corregir con IA": the review's findings back to the AI.
    Fix,
    /// How the AI's correction went.
    Fixed(Result<Corregido, String>),
    /// The AI's notes folded or unfolded.
    NotesToggled,
    /// A note of the AI marked as looked at, or not, by its index.
    NoteReviewed(i32),
    /// Only the takes with captions the AI wrote, or all of them.
    AiOnlyToggled,
}

/// What "Corregir con IA" came to.
#[derive(Debug)]
pub enum Corregido {
    /// A better plan, laid out and ready to add as a new version.
    Mejor(Project, Repaso),
    /// The AI's answer scored no better: the plan is as it was.
    SinMejora(Repaso),
    /// Nothing the AI could fix, or no AI to ask.
    Nada,
}

/// The script's state.
pub struct GuionPane {
    /// The project folder, when it is a montage.
    proyecto: Option<PathBuf>,
    encargo: Option<Encargo>,
    /// The job as read; its plan is the edited one.
    trabajo: Option<Trabajo>,
    plan: Option<PlanCrudo>,
    /// The plan as it was read, to tell an edit from one taken back by
    /// hand: toggling a word twice leaves nothing to undo.
    original: Option<Plan>,
    guion: Guion,
    /// The quality check of the plan as edited.
    avisos: Vec<Aviso>,
    /// How many characters fit across the pane, to break the takes by.
    /// Also read back from the window when publishing: the pane's first
    /// report of its width can come before anyone listens for it.
    columns: Cell<usize>,
    dirty: bool,
    busy: bool,
    status: String,
    /// Bumped whenever the takes must be drawn again. A caption being typed
    /// does not bump it: a new model would rebuild the field under the
    /// caret.
    revision: u64,
    published: Cell<u64>,
    /// The agent asked for the script to be applied once its turn is over.
    aplicar_al_acabar: bool,
    /// The guide's step while it is open. Kept over a `load`: laying out a
    /// version reads the script again in the middle of the guide.
    guia: Option<i32>,
    /// The AI's notes are unfolded. Kept over a `load`.
    notas_abiertas: bool,
    /// Only the takes with captions the AI wrote are shown. Kept over a
    /// `load`.
    solo_ia: bool,
}

impl Default for GuionPane {
    fn default() -> Self {
        Self {
            proyecto: None,
            encargo: None,
            trabajo: None,
            plan: None,
            original: None,
            guion: Guion::default(),
            avisos: Vec::new(),
            columns: Cell::new(40),
            dirty: false,
            busy: false,
            status: String::new(),
            revision: 1,
            published: Cell::new(0),
            aplicar_al_acabar: false,
            guia: None,
            notas_abiertas: false,
            solo_ia: false,
        }
    }
}

/// How many steps the guide has; the window's `GuionPanel.guide-steps`.
const PASOS_GUIA: i32 = 4;

impl GuionPane {
    /// Reads the plan of the project in `proyecto`, if it is a montage;
    /// otherwise the pane says it is not one.
    pub fn load(&mut self, proyecto: &Path) {
        let (columns, guia) = (self.columns.get(), self.guia);
        let (notas_abiertas, solo_ia) = (self.notas_abiertas, self.solo_ia);
        *self = Self {
            columns: Cell::new(columns),
            guia,
            notas_abiertas,
            solo_ia,
            ..Self::default()
        };
        let Some(encargo) = Encargo::leer(proyecto) else {
            return;
        };
        self.proyecto = Some(proyecto.to_path_buf());
        match Trabajo::leer(&encargo.trabajo)
            .and_then(|trabajo| Ok((PlanCrudo::leer(&encargo.trabajo)?, trabajo)))
        {
            Ok((plan, trabajo)) => {
                self.original = plan.plan().ok();
                self.plan = Some(plan);
                self.trabajo = Some(trabajo);
                self.encargo = Some(encargo);
                self.rebuild();
            }
            Err(error) => {
                log::warn!("guion: {error}");
                self.status = tf("guion.jobMissing", &[&encargo.trabajo.display()]);
                self.encargo = Some(encargo);
            }
        }
    }

    /// A montage has just been opened: the guide opens by itself the first
    /// time, until it has been closed once.
    pub fn open_guide_once(&mut self, seen: bool) {
        if self.linked() && !seen {
            self.guia = Some(0);
        }
    }

    /// Whether the open project is a montage with its plan at hand.
    pub fn linked(&self) -> bool {
        self.plan.is_some()
    }

    /// The script and its quality check again, from the plan as edited.
    fn rebuild(&mut self) {
        let (Some(plan), Some(trabajo)) = (self.plan.as_ref(), self.trabajo.as_mut()) else {
            return;
        };
        match plan.plan() {
            Ok(nuevo) => {
                self.dirty = self.original.as_ref() != Some(&nuevo);
                trabajo.plan = nuevo;
                self.guion = Guion::de(trabajo);
                self.avisos = revisar(self.encargo.as_ref(), trabajo);
            }
            Err(error) => self.status = error.to_string(),
        }
        self.revision += 1;
    }

    /// Whether the plan differs from the one that was read.
    fn edited(&self) -> bool {
        let actual = self.plan.as_ref().and_then(|plan| plan.plan().ok());
        actual.as_ref() != self.original.as_ref()
    }

    /// Applies one message.
    pub fn update(&mut self, msg: GuionMsg, studio: &mut Studio) {
        let index = |i: i32| i.max(0) as usize;
        match msg {
            GuionMsg::Resized(columns) => {
                let columns = index(columns).max(16);
                if columns != self.columns.get() {
                    self.columns.set(columns);
                    self.revision += 1;
                }
                return;
            }
            GuionMsg::Apply => return self.apply(studio),
            GuionMsg::GuideNext => {
                self.guia = self.guia.map(|paso| (paso + 1).min(PASOS_GUIA - 1));
                return;
            }
            GuionMsg::GuideBack => {
                self.guia = self.guia.map(|paso| (paso - 1).max(0));
                return;
            }
            GuionMsg::GuideOpen => {
                self.guia = Some(0);
                return;
            }
            GuionMsg::GuideClose => {
                self.guia = None;
                if !studio.prefs.montaje.guia_vista {
                    studio.prefs.montaje.guia_vista = true;
                    studio.prefs.save(&studio.host.dirs);
                }
                return;
            }
            GuionMsg::Prepared(result) => return self.prepared(result, studio),
            GuionMsg::Fix => return self.fix(studio),
            GuionMsg::Fixed(result) => return self.fixed(result, studio),
            GuionMsg::NotesToggled => {
                self.notas_abiertas = !self.notas_abiertas;
                self.revision += 1;
                return;
            }
            GuionMsg::AiOnlyToggled => {
                self.solo_ia = !self.solo_ia;
                self.revision += 1;
                return;
            }
            GuionMsg::NoteReviewed(n) => return self.note_reviewed(index(n)),
            GuionMsg::Revert => {
                if let Some(proyecto) = self.proyecto.clone() {
                    self.load(&proyecto);
                }
                return;
            }
            _ => {}
        }
        if self.busy {
            return;
        }
        let Some(plan) = self.plan.as_mut() else {
            return;
        };
        self.status.clear();
        match msg {
            GuionMsg::WordToggled(take, word) => plan.alternar_palabra(index(take), index(word)),
            GuionMsg::TakeRemoved(take) => plan.quitar_toma(index(take)),
            GuionMsg::TakeMoved(take, by) => plan.mover_toma(index(take), by),
            GuionMsg::CaptionEdited(k, text) => {
                // The words the field shows are already these; only the
                // plan and the script behind it change, not what is drawn.
                plan.cambiar_subtitulo(index(k), &text);
                for sub in self
                    .guion
                    .bloques
                    .iter_mut()
                    .flat_map(|b| &mut b.subtitulos)
                {
                    if sub.indice == index(k) {
                        sub.texto = text.clone();
                    }
                }
                self.dirty = self.edited();
                return;
            }
            GuionMsg::CaptionRemoved(k) => plan.quitar_subtitulo(index(k)),
            GuionMsg::ResourceRemoved(k) => plan.quitar_recurso(index(k)),
            _ => return,
        }
        self.rebuild();
    }

    /// Writes the plan back to the job, then lays it out on a worker.
    fn apply(&mut self, studio: &mut Studio) {
        let (Some(proyecto), Some(encargo), Some(plan)) = (
            self.proyecto.clone(),
            self.encargo.clone(),
            self.plan.as_ref(),
        ) else {
            return;
        };
        if self.busy {
            return;
        }
        if self.dirty {
            if let Err(error) = plan.guardar(&encargo.trabajo, &t("guion.editedNote")) {
                self.status = error.to_string();
                studio.notify(&self.status, true);
                return;
            }
        }
        self.busy = true;
        self.status = t("guion.applying");
        let dirs = studio.host.dirs.clone();
        crate::host::spawn_in_project(
            move || montaje_textos::preparar(&dirs, &encargo, &proyecto, &Parada::default()),
            |studio, _, _, result| studio.handle(Msg::Guion(GuionMsg::Prepared(result))),
        );
    }

    /// "Corregir con IA": the edits kept first, as "Crear versión" does,
    /// then the plan goes to the AI with what the review found, on a
    /// worker; a better plan is laid out there too.
    fn fix(&mut self, studio: &mut Studio) {
        let (Some(proyecto), Some(encargo), Some(plan)) = (
            self.proyecto.clone(),
            self.encargo.clone(),
            self.plan.as_ref(),
        ) else {
            return;
        };
        if self.busy {
            return;
        }
        if self.dirty {
            if let Err(error) = plan.guardar(&encargo.trabajo, &t("guion.editedNote")) {
                self.status = error.to_string();
                studio.notify(&self.status, true);
                return;
            }
        }
        self.busy = true;
        self.status = t("guion.fixing");
        let datos = crate::panes::montaje::datos(studio);
        let env_viejo = crate::panes::montaje::env_viejo(studio);
        let ia = studio.prefs.montaje.ia.clone();
        let dirs = studio.host.dirs.clone();
        crate::host::spawn_in_project(
            move || {
                let claves = llavero::claves(&LlaveroSistema, &env_viejo);
                let parada = Parada::default();
                let repaso =
                    crate::panes::montaje_plan::corregir(&datos, claves, &encargo, &ia, &parada)?;
                match repaso {
                    Some(repaso) if repaso.mejor => {
                        let nuevo = montaje_textos::preparar(&dirs, &encargo, &proyecto, &parada)?;
                        Ok(Corregido::Mejor(nuevo, repaso))
                    }
                    Some(repaso) => Ok(Corregido::SinMejora(repaso)),
                    None => Ok(Corregido::Nada),
                }
            },
            |studio, _, _, result| studio.handle(Msg::Guion(GuionMsg::Fixed(result))),
        );
    }

    /// The AI's correction is back: a better plan joins the project as
    /// the next version; otherwise the pane says why nothing changed.
    fn fixed(&mut self, result: Result<Corregido, String>, studio: &mut Studio) {
        match result {
            Ok(Corregido::Mejor(nuevo, repaso)) => {
                let antes = self.encargo.as_ref().map_or(0, |e| e.version);
                self.prepared(Ok(nuevo), studio);
                let version = self.encargo.as_ref().map_or(0, |e| e.version);
                if version > antes {
                    self.status = tf(
                        "guion.fixed",
                        &[&version, &puntos(repaso.antes), &puntos(repaso.despues)],
                    );
                }
            }
            Ok(Corregido::SinMejora(repaso)) => {
                self.busy = false;
                self.status = tf(
                    "guion.fixNoBetter",
                    &[&puntos(repaso.antes), &puntos(repaso.despues)],
                );
                studio.notify(&self.status, false);
                self.reload_after_fix();
            }
            Ok(Corregido::Nada) => {
                self.busy = false;
                self.status = t("guion.fixNothing");
                self.reload_after_fix();
            }
            Err(error) => {
                self.busy = false;
                self.status = error;
                studio.notify(&t("guion.fixFailed"), true);
            }
        }
    }

    /// The plan as the job has it after a correction that changed nothing
    /// on the timelines (the edits were saved as a version first).
    fn reload_after_fix(&mut self) {
        let status = std::mem::take(&mut self.status);
        if let Some(proyecto) = self.proyecto.clone() {
            self.load(&proyecto);
        }
        self.status = status;
    }

    /// A note of the AI marked as looked at, or not: kept in the
    /// project's link so it stays marked.
    fn note_reviewed(&mut self, n: usize) {
        let (Some(proyecto), Some(encargo)) = (self.proyecto.as_ref(), self.encargo.as_mut()) else {
            return;
        };
        let Some(nota) = self
            .avisos
            .iter()
            .filter(|a| es_nota(a))
            .nth(n)
            .map(|a| a.texto.clone())
        else {
            return;
        };
        match encargo.notas_revisadas.iter().position(|r| *r == nota) {
            Some(k) => {
                encargo.notas_revisadas.remove(k);
            }
            None => encargo.notas_revisadas.push(nota),
        }
        if let Err(error) = encargo.escribir(proyecto) {
            self.status = error.to_string();
        }
        self.revision += 1;
    }

    /// The layout is ready: it joins the project as it stands now.
    fn prepared(&mut self, result: Result<Project, String>, studio: &mut Studio) {
        self.busy = false;
        let nuevo = match result {
            Ok(nuevo) => nuevo,
            Err(error) => {
                self.status = error;
                studio.notify(&t("guion.applyFailed"), true);
                return;
            }
        };
        let (Some(proyecto), Some(mut encargo)) = (self.proyecto.clone(), self.encargo.clone())
        else {
            return;
        };
        if let Err(error) = graft(studio, &mut encargo, nuevo) {
            self.status = error;
            studio.notify(&t("guion.applyFailed"), true);
            return;
        }
        // Opening loaded the script into the studio's pane, which this one
        // is about to be put back over; so this one loads it too.
        self.load(&proyecto);
        self.status = tf("guion.applied", &[&encargo.version]);
        studio.notify(&self.status, false);
    }

    /// Hands the script to the window. The takes only when they changed.
    pub fn publish(&self, app: &App) {
        let panel = app.global::<GuionPanel>();
        panel.set_linked(self.linked());
        panel.set_dirty(self.dirty);
        panel.set_busy(self.busy);
        panel.set_status(self.status.as_str().into());
        panel.set_guide(self.guia.unwrap_or(-1));
        let ancho = panel.get_columns();
        let otro_ancho = ancho > 0 && (ancho.max(16) as usize) != self.columns.get();
        if otro_ancho {
            self.columns.set(ancho.max(16) as usize);
        }
        if !otro_ancho && self.published.get() == self.revision {
            return;
        }
        self.published.set(self.revision);
        let version = self.encargo.as_ref().map(|e| e.version).unwrap_or(0);
        panel.set_summary(
            tf(
                "guion.summary",
                &[
                    &self.guion.bloques.len(),
                    &clock(self.guion.duracion()),
                    &version,
                ],
            )
            .into(),
        );
        let total = self.guion.bloques.len();
        let de_la_ia = |b: &guion::Bloque| b.subtitulos.iter().filter(|s| s.de_la_ia).count();
        let escritos: usize = self.guion.bloques.iter().map(de_la_ia).sum();
        panel.set_ai_captions(escritos as i32);
        panel.set_ai_only(self.solo_ia && escritos > 0);
        let blocks: Vec<GuionBlockData> = self
            .guion
            .bloques
            .iter()
            .enumerate()
            .filter(|(_, bloque)| !self.solo_ia || escritos == 0 || de_la_ia(bloque) > 0)
            .map(|(n, bloque)| {
                let take = bloque.toma as i32;
                let rows: Vec<GuionRowData> = guion::filas(&bloque.palabras, self.columns.get())
                    .into_iter()
                    .map(|range| GuionRowData {
                        words: model(
                            bloque.palabras[range]
                                .iter()
                                .map(|p| GuionWordData {
                                    take,
                                    i: p.i as i32,
                                    text: p.txt.as_str().into(),
                                    cut: p.quitada,
                                    filler: p.coletilla,
                                })
                                .collect(),
                        ),
                    })
                    .collect();
                GuionBlockData {
                    take,
                    clip: bloque.clip.as_str().into(),
                    kind: match bloque.tipo {
                        Tipo::Voz => 0,
                        Tipo::SoloAudio => 1,
                        Tipo::Plano => 2,
                    },
                    duration: clock(bloque.duracion).into(),
                    rows: model(rows),
                    captions: model(
                        bloque
                            .subtitulos
                            .iter()
                            .map(|s| GuionChipData {
                                index: s.indice as i32,
                                text: s.texto.as_str().into(),
                                note: s.estilo.as_str().into(),
                                ai: s.de_la_ia,
                            })
                            .collect(),
                    ),
                    resources: model(
                        bloque
                            .recursos
                            .iter()
                            .map(|r| GuionChipData {
                                index: r.indice as i32,
                                text: r.clip.as_str().into(),
                                note: [r.efecto.as_str(), r.garabato.as_str()]
                                    .iter()
                                    .filter(|s| !s.is_empty())
                                    .copied()
                                    .collect::<Vec<_>>()
                                    .join(" · ")
                                    .into(),
                                ai: false,
                            })
                            .collect(),
                    ),
                    first: n == 0,
                    last: n + 1 == total,
                }
            })
            .collect();
        panel.set_blocks(model(blocks));
        self.publish_review(&panel);
    }

    /// The review card: what to look at, the fixable ones counted for
    /// "Corregir con IA"; then the AI's notes, the important ones apart,
    /// each with whether someone marked it as looked at.
    fn publish_review(&self, panel: &GuionPanel<'_>) {
        let revisadas = self
            .encargo
            .as_ref()
            .map(|e| e.notas_revisadas.as_slice())
            .unwrap_or_default();
        let datos = |(n, a): (usize, &Aviso)| GuionWarningData {
            lines: model(
                guion::lineas(&a.texto, self.columns.get().saturating_sub(4))
                    .into_iter()
                    .map(SharedString::from)
                    .collect(),
            ),
            fixable: a.corregible(),
            reviewed: revisadas.contains(&a.texto),
            index: n as i32,
        };
        let hallazgos: Vec<GuionWarningData> = self
            .avisos
            .iter()
            .filter(|a| !es_nota(a))
            .enumerate()
            .map(datos)
            .collect();
        let notas: Vec<(usize, &Aviso)> =
            self.avisos.iter().filter(|a| es_nota(a)).enumerate().collect();
        let importante = |a: &Aviso| a.tipo == revision::Tipo::NotaIaImportante;
        panel.set_fixable_count(self.avisos.iter().filter(|a| a.corregible()).count() as i32);
        panel.set_warnings(model(hallazgos));
        panel.set_important(model(
            notas.iter().copied().filter(|(_, a)| importante(a)).map(datos).collect(),
        ));
        panel.set_notes(model(
            notas.iter().copied().filter(|(_, a)| !importante(a)).map(datos).collect(),
        ));
        panel.set_notes_open(self.notas_abiertas);
        let texto: Vec<String> = notas
            .iter()
            .map(|(_, a)| {
                let marca = if importante(a) { t("guion.importantMark") } else { String::new() };
                format!("- {marca}{}", a.texto)
            })
            .collect();
        panel.set_notes_text(format!("{}\n{}", t("guion.notesTitle"), texto.join("\n")).into());
    }
}

/// Whether a warning is one of the AI's notes rather than the review's.
fn es_nota(aviso: &Aviso) -> bool {
    matches!(
        aviso.tipo,
        revision::Tipo::NotaIa | revision::Tipo::NotaIaImportante
    )
}

/// A review score as the pane says it: "3,25".
fn puntos(valor: f64) -> String {
    if valor.is_finite() {
        // A score that rounds to nothing reads 0,00, never -0,00.
        let valor = if valor.abs() < 0.005 { 0.0 } else { valor };
        format!("{valor:.2}").replace('.', ",")
    } else {
        "—".to_owned()
    }
}

/// What the quality check finds in the plan, then the AI's own notes on it
/// (a part of the script with no recording, captions it wrote itself);
/// only the notes when the plan cannot be laid out (the pane says why when
/// it is applied).
fn revisar(encargo: Option<&Encargo>, trabajo: &Trabajo) -> Vec<Aviso> {
    let mut avisos = match encargo {
        Some(encargo) => encargo.revisar(trabajo).unwrap_or_else(|error| {
            log::warn!("guion: no review: {error}");
            Vec::new()
        }),
        None => Vec::new(),
    };
    avisos.extend(montaje::revision::notas(&trabajo.plan));
    avisos
}

/// Adds a laid-out montage to the open project as new timelines: the
/// project is saved as it stands with them, the link to the job written
/// beside it, and the project opened again with the first of them in
/// front.
pub(crate) fn graft(
    studio: &mut Studio,
    encargo: &mut Encargo,
    nuevo: Project,
) -> Result<(), String> {
    studio.flush_commit();
    studio.pause();
    let session = studio
        .session
        .as_mut()
        .ok_or_else(|| t("montaje.noProject"))?;
    let proyecto = PathBuf::from(session.path());
    let (path, documento) = session.prepare_save(None);
    let documento = encargo
        .injertar(&documento, nuevo)
        .map_err(|error| error.to_string())?;
    projects::save_ordered(&path, &documento, projects::ticket())?;
    encargo
        .guardar(&proyecto)
        .map_err(|error| error.to_string())?;
    // What is on disk is the project with the new timelines; the session
    // is let go without saving over it, and opened again. The chat is about
    // this same project, so it stays.
    let chat = std::mem::take(&mut studio.asistente);
    studio.release_project();
    let abierto = projects::open(&path).and_then(|info| studio.open_project(info));
    studio.asistente = chat;
    abierto
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// "0:42", "1:05".
fn clock(seconds: f64) -> SharedString {
    let total = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", total / 60, total % 60).into()
}
