//! Discord's `hosted::RadioGroup`.
//!
//! Read off the report form's radio question, which builds one by an
//! `ElementId` from "report-radio", `new(id)`, `options` over its answers
//! (each a `RadioOption::new(value, label)`), `value`, `on_change` and
//! `into_any_element`.

use crate::{
   Found,
   index::{
      Index,
      Op,
      flow::Val,
   },
   locate::{
      gpui_layout::handler_store,
      hosted::{
         Call,
         anchored_calls,
         empty_vec,
         extent,
         inlined,
         into_any,
         is_addr,
      },
      regs_of,
   },
};

const ANCHOR: &[u8] = b"report-radio";
/// A `Vec`'s dangling pointer before it allocates, its element's alignment.
const OPTION_ALIGN: u64 = 8;
/// How many calls deep `options` builds each `RadioOption`: 2498 does it in
/// a fold closure under `Vec::extend`.
const OPTION_DEPTH: usize = 3;
/// Past the value and the label, each a 24-byte `SharedString`.
const OPTION_LEAST: usize = 0x30;

/// Discord's `RadioGroup` builders. Each takes its return slot first and
/// moves the group in from its next argument.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Radio {
   /// `RadioGroup::new(sret, &ElementId)`, moving the id in.
   pub new:         usize,
   /// `RadioOption::new(sret, &String value, &String label)`, moving both
   /// in (Discord frees them, so they come from its allocator).
   pub option_new:  usize,
   /// `RadioGroup::value(sret, self, &Option<String>)`, the picked option's
   /// value, moved in like `option_new`'s.
   pub value:       usize,
   /// `into_any_element(sret, &self, &Location)`.
   pub into_any:    usize,
   /// The `ElementId` `new` takes.
   pub id_size:     usize,
   /// The `Vec<RadioOption>` `new` leaves empty.
   pub options:     usize,
   pub option_size: usize,
   /// `Option<Rc<dyn Fn(SharedString, &mut Window, &mut App)>>`, data
   /// pointer and then vtable. The closure owns the value and drops it.
   pub on_change:   usize,
   pub size:        usize,
}

/// The builders, or `None` on a build that inlines them.
pub fn radio(ix: &Index<'_>) -> Found<Option<Radio>> {
   let (page, hit, calls) = anchored_calls(ix, ANCHOR)?;
   if inlined(ix, &page, hit) {
      return Ok(None);
   }
   let (end, into_any) = into_any(ix, &calls)?;
   let calls = &calls[..end];
   let len = u64::try_from(ANCHOR.len()).map_err(|err| err.to_string())?;
   let id = calls
      .iter()
      .position(|call| is_addr(call.args[0], hit) && call.args[1] == Val::Imm(len))
      .ok_or_else(|| format!("{page:?} doesn't make the radio's ElementId"))?;
   let id_size = extent(ix, calls[id].callee, 8)?;
   let calls = &calls[id + 1..];

   // `new` is the call opening the options `Vec`, and `on_change` the last
   // to store a handler. `options` and then `value` sit between them.
   let (new_at, options) = calls
      .iter()
      .enumerate()
      .find_map(|(at, call)| empty_vec(ix, call.callee, OPTION_ALIGN).ok().map(|vec| (at, vec)))
      .ok_or("RadioGroup::new not found")?;
   let (change_at, (on_change, size)) = calls
      .iter()
      .enumerate()
      .rev()
      .find_map(|(at, call)| handler_store(ix, call.callee).map(|found| (at, found)))
      .ok_or("RadioGroup::on_change not found")?;
   let [setter, value] = calls
      .get(new_at + 1..change_at)
      .ok_or("RadioGroup::on_change before new")?
   else {
      return Err(format!(
         "{} calls between RadioGroup::new and on_change",
         change_at.saturating_sub(new_at + 1)
      ));
   };
   let option_new = option_new(ix, setter.callee)?;
   let option_size = extent(ix, option_new, 8)?;
   if option_size < OPTION_LEAST {
      return Err(format!("{option_new:#x} builds a {option_size:#x}-byte RadioOption"));
   }
   if options + 24 > size || on_change + 16 > size {
      return Err(format!(
         "fields at {options:#x} and {on_change:#x} past a {size:#x}-byte RadioGroup"
      ));
   }
   Ok(Some(Radio {
      new: calls[new_at].callee,
      option_new,
      value: value.callee,
      into_any,
      id_size,
      options,
      option_size,
      on_change,
      size,
   }))
}

/// `RadioOption::new` under `options`, the first call (breadth first)
/// building into a stack slot from two more of its own, the value and label
/// it moves in.
fn option_new(ix: &Index<'_>, options: usize) -> Found<usize> {
   let mut level = vec![options];
   for _ in 0..OPTION_DEPTH {
      let calls = level
         .iter()
         .filter_map(|&func| ix.func(func).ok())
         .flat_map(|func| calls_in(ix, &func.flat_steps()))
         .collect::<Vec<_>>();
      if let Some(call) = calls.iter().find(|call| {
         matches!(
            (call.args[0], call.args[1]),
            (Val::Stack(value), Val::Stack(label)) if value != label
         )
      }) {
         return Ok(call.callee);
      }
      // In call order, so `Vec::extend` comes before the drops after it.
      level.clear();
      for call in &calls {
         if !level.contains(&call.callee) {
            level.push(call.callee);
         }
      }
   }
   Err(format!("no RadioOption::new under {options:#x}"))
}

/// Every call `steps` make, with what their argument registers hold.
fn calls_in(ix: &Index<'_>, steps: &[crate::index::Step]) -> Vec<Call> {
   let regs = regs_of(ix, steps);
   steps
      .iter()
      .zip(&regs)
      .filter_map(|(step, regs)| {
         let Op::Call(callee) = step.op else {
            return None;
         };
         Some(Call {
            callee,
            args: std::array::from_fn(|at| {
               ix.isa
                  .slot_arg(at)
                  .map_or(Val::Unknown, |reg| regs[usize::from(reg)])
            }),
         })
      })
      .collect()
}
