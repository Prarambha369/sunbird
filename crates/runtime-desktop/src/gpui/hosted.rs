//! Discord's own hosted components for wasm plugin pages, built through the
//! builders `phoenix_sigs::locate::hosted` reads off Discord's call sites. A
//! component a build lacks stays unavailable: nothing imitates it.

use std::{
   ffi::c_void,
   mem::MaybeUninit,
   sync::OnceLock,
};

use phoenix_sigs::{
   layout,
   locate::hosted::segmented::{
      self,
      Segmented,
   },
};

use super::{
   RawAnyElement,
   RcFnVtbl,
   SYMBOLS,
   Scratch,
   alloc_rc_u64,
   host_alloc,
   intern,
};
use crate::sret_wrap;

type Raw = Scratch<{ layout::SCRATCH_CAP }>;
/// A `Vec`: capacity, pointer, length.
type RawVec = [usize; 3];

/// `new(sret, id ptr, id len)`.
type NewFn = unsafe extern "C" fn(*mut Raw, *const u8, usize) -> *mut Raw;
/// `SegmentedOption::new(sret, value ptr, value len, label ptr, label len)`.
type OptionNewFn = unsafe extern "C" fn(*mut u8, *const u8, usize, *const u8, usize) -> *mut u8;
/// A setter taking a `&'static str`, moving `self` into the return slot.
type StrSetterFn = unsafe extern "C" fn(*mut Raw, *mut Raw, *const u8, usize) -> *mut Raw;
type IntoAnyFn =
   unsafe extern "C" fn(*mut RawAnyElement, *mut Raw, *const c_void) -> *mut RawAnyElement;

struct SegmentedSymbols {
   new:         NewFn,
   option_new:  OptionNewFn,
   value:       StrSetterFn,
   into_any:    IntoAnyFn,
   options:     usize,
   option_size: usize,
   on_change:   usize,
}

static SEGMENTED: OnceLock<SegmentedSymbols> = OnceLock::new();

/// Resolves the hosted components, after [`super::locate`].
pub fn locate(ix: &crate::located::LazyIndex<'_>) {
   locate_segmented(ix);
}

fn locate_segmented(ix: &crate::located::LazyIndex<'_>) {
   let located = crate::located::get("hosted::segmented", || segmented::segmented(ix))
      .and_then(|found| {
         found
            .map(|s| {
               Ok(Segmented {
                  new: sret_wrap(s.new)?,
                  option_new: sret_wrap(s.option_new)?,
                  value: sret_wrap(s.value)?,
                  into_any: sret_wrap(s.into_any)?,
                  ..s
               })
            })
            .transpose()
      });
   let found = match located {
      Ok(Some(found)) => found,
      Ok(None) => {
         log::info!("desktop gpui: this build has no SegmentedControl to build");
         return;
      },
      Err(err) => {
         log::warn!("desktop gpui: {err}, no segmented controls");
         return;
      },
   };
   if found.size > layout::SCRATCH_CAP {
      log::warn!("desktop gpui: SegmentedControl is {:#x} bytes", found.size);
      return;
   }
   // SAFETY: decoded from the Go Live quality upsell, which calls them with
   // these Rust-ABI signatures.
   let symbols = unsafe {
      SegmentedSymbols {
         new:         std::mem::transmute::<usize, NewFn>(found.new),
         option_new:  std::mem::transmute::<usize, OptionNewFn>(found.option_new),
         value:       std::mem::transmute::<usize, StrSetterFn>(found.value),
         into_any:    std::mem::transmute::<usize, IntoAnyFn>(found.into_any),
         options:     found.options,
         option_size: found.option_size,
         on_change:   found.on_change,
      }
   };
   let _ = SEGMENTED.set(symbols);
   log::info!("desktop gpui: resolved SegmentedControl builders {found:x?}");
}

/// Whether this build has a `SegmentedControl` to build.
pub fn has_segmented() -> bool {
   SEGMENTED.get().is_some()
}

/// Discord's `SegmentedControl` over `labels`, showing `chosen`, whose
/// `on_change` calls `vtbl` with `action_id` and the picked option's index
/// as its value.
pub fn segmented(
   id: &str,
   labels: &[&str],
   chosen: Option<usize>,
   vtbl: *const RcFnVtbl,
   action_id: u64,
) -> Option<RawAnyElement> {
   let seg = SEGMENTED.get()?;
   let sym = SYMBOLS.get()?;
   let rc_ptr = alloc_rc_u64(action_id)?;
   let id = intern(id);
   let options: RawVec = if labels.is_empty() {
      [0, 8, 0]
   } else {
      let buf = host_alloc(labels.len() * seg.option_size, 8)?;
      for (at, label) in labels.iter().enumerate() {
         let value = intern(&at.to_string());
         let label = intern(label);
         // SAFETY: each option goes in its own `option_size` bytes of `buf`,
         // which Discord's allocator sized for all of them.
         unsafe {
            (seg.option_new)(
               buf.add(at * seg.option_size),
               value.as_ptr(),
               value.len(),
               label.as_ptr(),
               label.len(),
            );
         }
      }
      [labels.len(), buf as usize, labels.len()]
   };
   let mut a = Raw::zeroed();
   let mut b = Raw::zeroed();
   // SAFETY: `new` builds into a buffer `locate_segmented` checked fits it,
   // and its `Vec` of options is still empty, so the options' `Vec` replaces
   // it without leaking. Discord's allocator owns `buf`, so the control frees
   // it as its own.
   let control = unsafe {
      (seg.new)(&raw mut a, id.as_ptr(), id.len());
      a.put(seg.options, options);
      match chosen {
         Some(at) => {
            let value = intern(&at.to_string());
            (seg.value)(&raw mut b, &raw mut a, value.as_ptr(), value.len());
            &mut b
         },
         None => &mut a,
      }
   };
   // The default `on_change` is `None`, which owns nothing.
   control.put(seg.on_change, rc_ptr);
   control.put(seg.on_change + 8, vtbl);
   let mut out = MaybeUninit::<RawAnyElement>::uninit();
   // SAFETY: moves the control into a 32-byte `AnyElement`.
   unsafe {
      (seg.into_any)(out.as_mut_ptr(), control, sym.caller_loc);
      Some(out.assume_init())
   }
}
