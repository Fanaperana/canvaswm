//! Stable render-element identities across frames.
//!
//! Smithay's damage tracking compares elements by [`Id`] between frames. If
//! every frame creates fresh ids (the naive `Id::new()` per element), the
//! whole screen is treated as damaged and redrawn every frame — very costly
//! on software renderers and wasteful everywhere.
//!
//! This module hands out the *same* id (and, for shaders, the same element)
//! for the same logical thing, keyed by call site plus an index. Only
//! elements whose geometry, colour or uniforms actually changed produce
//! damage. Entries that go unused for a whole frame are dropped by
//! [`end_frame`].

use std::{cell::RefCell, collections::HashMap};

use smithay::{
    backend::renderer::{
        element::{solid::SolidColorRenderElement, Id, Kind},
        gles::{element::PixelShaderElement, GlesPixelProgram, Uniform},
        utils::CommitCounter,
    },
    utils::{Logical, Physical, Rectangle},
};

/// Identifies one logical element: (call site, index a, index b).
pub type Key = (&'static str, i64, i64);

/// Build a [`Key`] unique to the call site.
#[macro_export]
macro_rules! stable_key {
    ($a:expr, $b:expr) => {
        (concat!(file!(), ":", line!()), ($a) as i64, ($b) as i64)
    };
    ($a:expr) => {
        $crate::stable_key!($a, 0)
    };
    () => {
        $crate::stable_key!(0, 0)
    };
}

struct SolidEntry {
    id: Id,
    color: [f32; 4],
    commit: CommitCounter,
    used: bool,
}

struct ShaderEntry {
    element: PixelShaderElement,
    area: Rectangle<i32, Logical>,
    alpha: f32,
    uniforms: Vec<Uniform<'static>>,
    used: bool,
}

#[derive(Default)]
struct Cache {
    solids: HashMap<Key, SolidEntry>,
    shaders: HashMap<Key, ShaderEntry>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// A solid-colour rectangle with a stable id.
pub fn solid(
    key: Key,
    geo: Rectangle<i32, Physical>,
    color: [f32; 4],
    kind: Kind,
) -> SolidColorRenderElement {
    CACHE.with_borrow_mut(|c| {
        let e = c.solids.entry(key).or_insert_with(|| SolidEntry {
            id: Id::new(),
            color,
            commit: CommitCounter::default(),
            used: true,
        });
        if e.color != color {
            e.color = color;
            e.commit.increment();
        }
        e.used = true;
        SolidColorRenderElement::new(e.id.clone(), geo, e.commit, color, kind)
    })
}

/// A pixel-shader quad that keeps its id; it's only marked changed when its
/// area or uniforms differ from last frame.
pub fn shader(
    key: Key,
    program: &GlesPixelProgram,
    area: Rectangle<i32, Logical>,
    alpha: f32,
    uniforms: Vec<Uniform<'static>>,
    kind: Kind,
) -> PixelShaderElement {
    CACHE.with_borrow_mut(|c| {
        let fresh = || ShaderEntry {
            element: PixelShaderElement::new(
                program.clone(),
                area,
                None,
                alpha,
                uniforms.clone(),
                kind,
            ),
            area,
            alpha,
            uniforms: uniforms.clone(),
            used: true,
        };
        let e = c.shaders.entry(key).or_insert_with(fresh);
        if e.alpha != alpha {
            // Alpha is fixed at construction; rebuild (rare).
            *e = fresh();
        }
        if e.area != area {
            e.element.resize(area, None);
            e.area = area;
        }
        if e.uniforms != uniforms {
            e.element.update_uniforms(uniforms.clone());
            e.uniforms = uniforms;
        }
        e.used = true;
        e.element.clone()
    })
}

/// Drop entries that weren't used since the previous call. Call once per
/// composed frame, after all elements were generated.
pub fn end_frame() {
    CACHE.with_borrow_mut(|c| {
        c.solids.retain(|_, e| std::mem::take(&mut e.used));
        c.shaders.retain(|_, e| std::mem::take(&mut e.used));
    });
}
