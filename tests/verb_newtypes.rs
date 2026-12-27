//! Messages (docs/src/spec/passages.md): a passage that gives its input
//! back is `M & T -> T`, never `… & T -> X` with `X = T`. The checker cannot
//! enforce the spelling: `Contents & Path -> Written` is the evidence a write
//! returns, `Json & Text -> Field` looks a field up: queries, written as a
//! message in disguise would be. So the corpus is pinned instead. Every
//! passage under `packages/`, `examples/`, `docs/src/` and `canonc/` that
//! answers another name for one of its own inputs that is not a scalar is
//! listed below with the reason it is a query; a new one is a review
//! question, answered by turning it into a message or adding it here.
//!
//! Types that stand for a scalar (`Json = Text`, `Seed = Int`) are values,
//! not state, and stay out of the pin: `Text -> Uppercased` gives a new
//! text, it does not change one.

use canon::syntax::parser::parse;
use canon::syntax::tree::{Item, Kind, Node};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const PINNED: &[&str] = &[
    // What a value flows into, and which of its answers stay, are asked of it.
    "canonc/src/checked/denials.can: Block & Spot & Voyage -> Ensuing",
    "canonc/src/checked/denials.can: Exits & Receiving & Registry & Type -> Staying",
    "canonc/src/checked/denials.can: Steps & Voyage -> Upcoming",
    // Setting a value aside is a move that several moves are made of.
    "canonc/src/decision/moved.can: Binder & Casts & Glossary & Moved -> Unhidden",
    "canonc/src/decision/moved.can: Binder & Glossary & Moved & Reading -> Parted",
    // A WIT file is read one lexeme, one name and one file at a time.
    "canonc/src/interfaces/lexemes.can: Cursor & Lexemes & Text -> Gleaned",
    "canonc/src/interfaces/lore.can: Cursor & Lexemes & Nicknames & Package -> Nicknamed",
    "canonc/src/interfaces/lore.can: Cursor & Lexemes & Nicknames & Package -> Nicknaming",
    "canonc/src/interfaces/lore.can: Lore & Package & Text -> Shelved",
    "canonc/src/interfaces/lore.can: Lore & Package & Texts -> Library",
    "canonc/src/interfaces/lore.can: Lore & Texts -> Library",
    "canonc/src/interfaces/shape.can: Shape -> Weighed",
    // What a program declares and says is read one declaration at a time.
    "canonc/src/checked/choices.can: Choice & Choices & Title -> Chosen",
    "canonc/src/checked/choices.can: Choice & Choices -> Supplied",
    "canonc/src/checked/choices.can: Choices & Item -> Chosen",
    "canonc/src/checked/echoes.can: Echoed & Mention -> Hearing",
    "canonc/src/checked/heads.can: Sites -> Within",
    "canonc/src/checked/incomplete.can: Guests & IsLoose & Registry & Seats & Threshold -> Seated",
    "canonc/src/checked/incomplete.can: Guests & IsLoose & Registry & Seats -> Seated",
    "canonc/src/checked/made.can: Type -> Made",
    "canonc/src/checked/makers.can: Item & Makers -> Stocked",
    "canonc/src/checked/outcomes.can: Methods & Outcome & Outcomes -> Recorded",
    "canonc/src/checked/parts.can: Parts & Registry & Sought -> Reached",
    "canonc/src/checked/registry.can: Cases & Item -> Cased",
    "canonc/src/checked/registry.can: Declarations & Item -> Declaring",
    "canonc/src/checked/unfurnished.can: Mending & Mold & Sharing & Title -> Amended",
    // What is reached goes on from what was, one name at a time.
    "canonc/src/checked/unused.can: Expanse & Frontier & Ropes -> Reaching",
    "canonc/src/checked/unused.can: Expanse & Ropes & Title -> Swept",
    "canonc/src/checked/unused.can: Frontier & Holder & Ropes -> Tied",
    "canonc/src/checked/unused.can: Item & Ropes -> Reversing",
    // What a type is under its names, and which of them a WIT type takes.
    "canonc/src/checked/bedrock.can: Registry & Type -> Bedrock",
    "canonc/src/checked/is-suited.can: Arms -> Padded",
    "canonc/src/checked/moorings.can: Arms & Lore & Types -> Lineup",
    "canonc/src/checked/picks.can: Picks & Rung & Ticks -> Pick",
    // The nearest name so far, once another is heard.
    "canonc/src/checked/nudge.can: Front & Guessed -> Overtaken",
    "canonc/src/checked/nudge.can: Guessed & Rival -> Nearer",
    // An expression without its last step, or any, is an expression.
    "canonc/src/checked/blocks.can: Spot -> Rooted",
    "canonc/src/checked/passing.can: Expr -> Earlier",
    // An expression of the core is built one step at a time.
    "canonc/src/core/built.can: Arguments & Expr & Title -> Piped",
    "canonc/src/core/built.can: Expr & Step -> Built",
    "canonc/src/core/built.can: Expr & Title -> Parted",
    "canonc/src/core/built.can: Expr & Title -> Yielded",
    "canonc/src/core/built.can: Expr -> Raised",
    // A value where another type is asked for is told the way there.
    "canonc/src/core/coerced.can: Coerced & Kind & Node & Setting & Wanted -> Renaming",
    "canonc/src/core/coerced.can: Coerced & Traces -> Augmented",
    "canonc/src/core/coerced.can: Expr & Kind & Setting -> Stripped",
    "canonc/src/core/elect.can: Coerced & Kinds & Node & Setting -> Retold",
    "canonc/src/core/elect.can: Glossary & Kinds -> Deepest",
    "canonc/src/core/elect.can: Kind & Kinds & Setting & Wanted -> Bearings",
    "canonc/src/core/enclosed.can: Expr & Glossary & Kinds & Which -> Enclosed",
    "canonc/src/core/enclosed.can: Expr & Kinds & Which -> Lodged",
    "canonc/src/core/enclosed.can: Expr & Kinds -> Accepted",
    "canonc/src/core/relabelled.can: Expr & Title -> Retitled",
    // A value is put together piece by piece: what it is made of is spun,
    // poured, christened or claimed, and each is what it was made from.
    "canonc/src/core/attested.can: Expr & Grievance & Kind -> Plaint",
    "canonc/src/core/attested.can: Expr -> Grievance",
    "canonc/src/core/built.can: Arguments -> Fanned",
    "canonc/src/core/declaration.can: Texts & Types -> Herded",
    "canonc/src/core/declaration.can: Types -> Marshalled",
    "canonc/src/core/destined.can: Expr & Title -> Unsheathed",
    "canonc/src/core/enlisted.can: Arguments & Leadoff -> Marched",
    "canonc/src/core/fulfilled.can: Body & Item -> Inhabited",
    "canonc/src/core/fulfilled.can: Glossary & Passage & Traces -> Abrupt",
    "canonc/src/core/givers.can: Headings & Text -> Appending",
    "canonc/src/core/headed.can: Types -> Vacated",
    "canonc/src/core/lengthened.can: Glossary & Node & Scope -> Nesting",
    "canonc/src/core/needless.can: Casts & Forgone -> Bereft",
    "canonc/src/core/needless.can: Traces -> Faults",
    "canonc/src/core/poured.can: Melted & Pieces -> Stuck",
    "canonc/src/core/poured.can: Mould & Pieces -> Melted",
    "canonc/src/core/pouring.can: Node & Setting & Valued -> Brimmed",
    "canonc/src/core/principal.can: Glossary & Valued -> Uplifted",
    "canonc/src/core/rebuilt.can: Demands & Kinds -> Unclaimed",
    "canonc/src/core/rebuilt.can: Glossary & Kind & Kinds -> Fitting",
    "canonc/src/core/rebuilt.can: Kind & Kinds -> Namesakes",
    "canonc/src/core/refusing.can: Expr & Glossary & Kind & Kinds -> Refusing",
    "canonc/src/core/rendition.can: Glossary & Items & Operatives -> Briefed",
    "canonc/src/core/replying.can: Glossary & Kind & Valued -> Garnered",
    "canonc/src/core/strand.can: Batch & Glossary & Skein & Strands -> Spun",
    "canonc/src/core/strand.can: Batch & Skein -> Sealed",
    "canonc/src/core/strand.can: Expr & Skein -> Spliced",
    "canonc/src/core/tenets.can: Expr & Title -> Unbadged",
    "canonc/src/core/tenets.can: Expr -> Shredded",
    // Measures with what their unit holds, which the types declare.
    "canonc/src/core/tariff.can: Item & Tariff -> Priced",
    "canonc/src/core/tariff.can: Items & Tariff -> Tolled",
    "canonc/src/core/tenets.can: Expr -> Unseated",
    "canonc/src/core/tenets.can: Node -> Unsized",
    "canonc/src/core/transcript.can: Glossary & Manuscripts & Tariff -> Apprised",
    "canonc/src/core/undressed.can: Expr & Glossary & Kind -> Undressed",
    "canonc/src/kinds/nominated.can: Glossary & Kind & Title -> Nominated",
    // What is derived from a type's shape is an expression put together
    // around another, or the names it reaches gathered one by one.
    "canonc/src/derived/census.can: Census & Item -> Enlisted",
    "canonc/src/derived/codecs.can: Items & Written -> Codecs",
    "canonc/src/derived/codex.can: Arrow & Expr -> Lifted",
    "canonc/src/derived/codex.can: Codex & Expr & Lineage & Title -> Assayed",
    "canonc/src/derived/codex.can: Codex & Expr & Type -> Checked",
    "canonc/src/derived/codex.can: Codex & Expr & Type -> Climbed",
    "canonc/src/derived/codex.can: Expr & Grain -> Primary",
    "canonc/src/derived/displays.can: Items & Written -> Displays",
    "canonc/src/derived/displays.can: Pieces & Title -> Uttering",
    "canonc/src/derived/equalities.can: Census & Displayed & Links & Newtypes & Pending -> Likened",
    "canonc/src/derived/equalities.can: Items & Written -> Equalities",
    "canonc/src/derived/excerpts.can: Expr -> Preceding",
    "canonc/src/derived/link.can: Displayed & Links -> Kept",
    "canonc/src/derived/readers.can: Codex & Expr & Grain & Type -> Reading",
    "canonc/src/derived/readers.can: Codex & Expr & Title & Types -> Branching",
    "canonc/src/derived/readers.can: Codex & Expr & Title -> Concluded",
    "canonc/src/derived/readers.can: Codex & Expr & Title -> Optioned",
    "canonc/src/derived/readers.can: Codex & Expr & Type -> Reading",
    "canonc/src/derived/readers.can: Expr & Title -> Certain",
    // What is known at one point of a decision grows as it is asked, by each
    // reply too, a verdict is turned round or kept, and kinds are sifted. A
    // decision takes one name, one case or one value more, and its laws move
    // with what they are told of.
    "canonc/src/decision/baptism.can: Casts & Title -> Bystanders",
    "canonc/src/decision/baptism.can: Decision & Traces -> Tracked",
    "canonc/src/decision/branch.can: IsOne & Node & State & Texts & Whence -> Reworded",
    "canonc/src/decision/branch.can: IsTrue & Node & State -> Checking",
    "canonc/src/decision/branch.can: Relation & State -> Pairing",
    "canonc/src/decision/branch.can: Sizing & State -> Resized",
    "canonc/src/decision/cleft.can: Aside & Decision & Setting -> Veiled",
    "canonc/src/decision/cleft.can: Asides & Decision & Setting -> Sheathed",
    "canonc/src/decision/cleft.can: Body & Expr & Setting & Title -> Reworn",
    "canonc/src/decision/cleft.can: IsBound & Renames & State & Title -> Rebound",
    "canonc/src/decision/cleft.can: Renames & State -> Fresh",
    "canonc/src/decision/decision.can: Ballot & Cased & Verdict -> Posed",
    "canonc/src/decision/decision.can: Ballot & Cased -> Tallied",
    "canonc/src/decision/decision.can: Cased & Winners -> Contested",
    "canonc/src/decision/decision.can: Cased -> Freed",
    "canonc/src/decision/deemed.can: Coerced & Connective & Counterpart & Traces -> Coupled",
    "canonc/src/decision/deemed.can: Coerced & Connective & Nodes & Setting & State -> Linked",
    "canonc/src/decision/deemed.can: Coerced -> Denied",
    "canonc/src/decision/enacted.can: Decision & Deeds & Foregone & Setting & State -> Enacted",
    "canonc/src/decision/enacted.can: Glossary & Node & State -> Rendered",
    "canonc/src/decision/faring.can: Kinds & Quarry -> Akins",
    "canonc/src/decision/faring.can: Kinds -> Distinct",
    "canonc/src/decision/forks.can: Expr & Kind & Laws & Node & State -> Baptized",
    "canonc/src/decision/forks.can: Expr & Kind & Node & State -> Informed",
    "canonc/src/decision/forks.can: Glossary & Kinds -> Refusing",
    "canonc/src/decision/forks.can: Kinds -> Ranged",
    "canonc/src/decision/is-alone.can: Cased & Winners -> Rival",
    "canonc/src/decision/is-alone.can: Casts & Title -> Sharing",
    "canonc/src/decision/leaf.can: Casts & Decision & Setting & State & Winners -> Closed",
    "canonc/src/decision/leaf.can: Decision & Sequel -> Ensuing",
    "canonc/src/decision/leaf.can: Decision & Setting -> Silent",
    "canonc/src/decision/likened.can: Node -> Excluded",
    "canonc/src/decision/merged.can: Arm & Arms -> Enriched",
    "canonc/src/decision/merged.can: Arms -> Merged",
    "canonc/src/decision/moved.can: Binder & Casts & Holders & Moved & Node & Setting -> Displaced",
    "canonc/src/decision/moved.can: Binder & Casts & Moved & Node & Setting & Title -> Stepped",
    "canonc/src/decision/moved.can: Binder & Glossary & Moved & Title -> Shifted",
    "canonc/src/decision/moved.can: Binder & Stand & Telling -> Restood",
    "canonc/src/decision/moved.can: Binders & Casts & Moved & Node & Setting -> Moving",
    "canonc/src/decision/paralleled.can: Counterpart & Expr & IsTurned & Operating -> Oriented",
    "canonc/src/decision/rejoinder.can: Coerced & Setting & Which -> Ensconced",
    "canonc/src/decision/rejoinder.can: Coerced & Setting -> Reset",
    "canonc/src/decision/retyped.can: Arm & Type -> Reanswered",
    "canonc/src/decision/retyped.can: Body & Type -> Reanswering",
    "canonc/src/decision/retyped.can: Expr & Type -> Retyped",
    "canonc/src/decision/state.can: Kind & State & Title -> Bound",
    "canonc/src/decision/state.can: Like & Node & Ranges & State -> Narrowed",
    "canonc/src/decision/state.can: Node & State & Title -> Recalled",
    "canonc/src/decision/state.can: Node & State -> Introduced",
    "canonc/src/decision/state.can: Passage & State -> Entered",
    "canonc/src/decision/state.can: Reading & State -> Noted",
    "canonc/src/decision/state.can: State & Text -> Steered",
    "canonc/src/decision/state.can: State & Title -> Forgotten",
    "canonc/src/decision/verdict.can: IsContrary & Verdict -> Leaned",
    "canonc/src/decision/verdict.can: Verdict -> Flipped",
    "canonc/src/decision/weighed.can: Text & Wordings -> Echoed",
    // What a type is a name for, what it holds and what it becomes with its
    // letters told are other types, and how far a value is from one grows
    // as it is looked for.
    "canonc/src/kinds/builtin.can: Kind -> Possibly",
    "canonc/src/kinds/glossary.can: Glossary & Kind -> Beneath",
    "canonc/src/kinds/glossary.can: Glossary & Kind -> Member",
    "canonc/src/kinds/glossary.can: Glossary & Kind -> Root",
    "canonc/src/kinds/kind.can: Bindings & Kind -> Filled",
    "canonc/src/kinds/kind.can: Kind -> Asking",
    "canonc/src/kinds/figure.can: Glossary & Kind -> Figure",
    "canonc/src/kinds/figure.can: Glossary & Kind -> Prime",
    "canonc/src/kinds/figure.can: Glossary & Kind -> Sized",
    "canonc/src/kinds/reach.can: Bindings & Reach -> Restored",
    "canonc/src/kinds/reach.can: Far & Reach -> Added",
    "canonc/src/kinds/taker.can: Glossary & Kind & Title -> Performed",
    "canonc/src/kinds/yield.can: Kind -> Gathering",
    "canonc/src/kinds/yield.can: Kind -> Listed",
    // canonc's code builders give back new bytes built from the code they
    // were handed (a value parked, a section framed, a vector counted),
    // its string pool and its name catalog thread their search trees through result
    // newtypes, its tail-call pass marks the last calls of a body, and its
    // pruning stubs the bodies the entry never calls, and a JSON literal
    // gives each hole an `-> Encoded` step (an HTML literal `-> Escaped`), a repetition input spreads into its copies, and an `Append` wraps its element in a one-element list. It compiles itself, so it spells commands the message way only once it
    // can compile them.
    "canonc/src/catalog.can: Gathered & Key & Roster -> Filed",
    "canonc/src/code.can: Code & Suffix -> Grown",
    "canonc/src/catalog.can: Gathered & Rank & Roster & Variants -> Enrolled",
    "canonc/src/loaded/cargo.can: Depot & Volumes -> Tallies",
    "canonc/src/loaded/coinage.can: Defined & Origin & Title -> Recorded",
    "canonc/src/loaded/depot.can: Depot & Title & Volume & Volumes -> Rivals",
    "canonc/src/loaded/depot.can: Volumes -> Distinguished",
    "canonc/src/loaded/depot.can: Volumes -> Foreign",
    "canonc/src/loaded/divided.can: Lexicon & Links & Senses & Sites & Title -> Kept",
    "canonc/src/loaded/divided.can: Lexicon & Links & Senses & Sites & Title -> Parted",
    "canonc/src/loaded/divided.can: Lexicon & Links & Sites -> Divided",
    "canonc/src/loaded/divided.can: Lexicon & Links & Sites -> Halves",
    "canonc/src/loaded/entries.can: Entries & Item -> Entered",
    "canonc/src/loaded/entries.can: Entries & Renderings & Title -> Entered",
    "canonc/src/loaded/find.can: Title & Volume & Volumes -> Chosen",
    "canonc/src/loaded/haul.can: Depot & Haul & Heard & Titles & Volume -> Combed",
    "canonc/src/loaded/haul.can: Depot & Haul & Volume -> Boarded",
    "canonc/src/loaded/haul.can: Depot & Haul & Volume -> Stowed",
    "canonc/src/loaded/haul.can: Depot & Haul & Volumes -> Hauled",
    "canonc/src/loaded/haul.can: Find & Haul & Title & Volume -> Noticed",
    "canonc/src/loaded/haul.can: Haul & Volume -> Marked",
    "canonc/src/loaded/haul.can: Item & Marks & Volume -> Noted",
    "canonc/src/loaded/heard.can: Cursor & Heard & Source -> Hearing",
    "canonc/src/loaded/lexicon.can: Coinage & Sense -> Welcomed",
    "canonc/src/loaded/lexicon.can: Coinage & Senses -> Admitted",
    "canonc/src/loaded/lexicon.can: Coinage & Senses -> Akin",
    "canonc/src/loaded/nearest.can: Depot & Lead & Title & Trail -> Trod",
    "canonc/src/loaded/nearest.can: Depot & Sought & Title & Trail & Volume -> Reached",
    "canonc/src/loaded/seat.can: Homes & Sense -> Shared",
    "canonc/src/lowered.can: Arguments & Found & Scope & Type -> Sent",
    "canonc/src/lowered.can: Code & Named & Scope -> Stored",
    "canonc/src/lowered.can: Labels & Types -> Strangers",
    "canonc/src/wasm.can: Code & Section -> Framed",
    "canonc/src/wasm.can: Code -> Counted",
    "canonc/src/pool.can: Address & Gathered & Pool & Shelf -> Stocked",
    "canonc/src/pruned.can: Bodies & Gathered & Live -> Stubbed",
    "canonc/src/printing.can: Expr & Named -> Printing",
    "canonc/src/printing.can: Named & Pieces -> Printed",
    "canonc/src/pool.can: Address & Literal & Shelf -> Placed",
    "canonc/src/tailed.can: Body -> Tailed",
    "canonc/src/tailed.can: Expr -> Ending",
    "canonc/src/tailed.can: Step -> Final",
    // canonc hands each input the argument that fits it: the bindings come
    // back in the order in which the inputs take them.
    "canonc/src/lowered.can: Bindings & Catalog & Items & Named & Types -> Fitting",
    // What a command's call hands over is its message: the arguments build
    // it, or the `Unit` one the arm bound stands for itself.
    // A Float's digits: a division gives the next digit of its quotient and
    // what is left to divide.
    "packages/canon/src/float/magnitude.can: DecimalDivided & LimbsDivisor & LimbsFloor -> DecimalTaken",
    "packages/canon/src/float/magnitude.can: DecimalDivided & LimbsDivisor -> DecimalStep",
    // Who waits for a place looks again, knowing who had it and since when.
    "packages/canon/src/fs/place-lock.can: LockTurn -> LockTurned",
    // canonc's generics: an instance is a new tree with formals replaced
    // (types, expressions, arms, a dispatch's patterns specialized), and
    // inference folds the arguments found so far into the next guess.
    "canonc/src/lowered.can: Actuals & Bindings & Type & Typedef & Types -> Matching",
    "canonc/src/lowered.can: Arms & Variants -> Specified",
    "canonc/src/lowered.can: Variant & Variants -> Concrete",
    "canonc/src/actualized.can: Actuals & Arms -> Actualized",
    "canonc/src/fleshed.can: Actuals & Gathered & Type -> Actual",
    "canonc/src/fleshed.can: Actuals & Variant -> Fleshed",
    "canonc/src/instance.can: Actuals & Arm & Catalog & Formals & Items -> Rearmed",
    "canonc/src/instance.can: Actuals & Catalog & Expr & Formals & Items -> Recast",
    "canonc/src/instance.can: Actuals & Catalog & Formals & Items & Operand -> Reworded",
    "canonc/src/instance.can: Actuals & Catalog & Formals & Items & Step -> Restepped",
    "canonc/src/instance.can: Actuals & Catalog & Formals & Items & Type -> Generalized",
    "canonc/src/instance.can: Actuals & Catalog & Formals & Items & Pieces -> Repieced",
    "canonc/src/instance.can: Actuals & Call & Catalog & Formals & Items -> Recalled",
    "canonc/src/instance.can: Instance & Items & Named -> Admitted",
    "canonc/src/instance.can: Catalog & Items & Named -> Granted",
    "canonc/src/spread.can: Inputs -> Unrolled",
    "canonc/src/spread.can: Items -> Spread",
    // A function becomes a type and its constructor, for the later phases.
    "canonc/src/parted.can: Items & Signature -> Halved",
    "canonc/src/parted.can: Items -> Parted",
    "canonc/src/typed.can: Items -> Typed",
    "canonc/src/typed.can: Parameter -> Bounded",
    "canonc/src/instantiable.can: Actuals & Arrow & Named -> Completed",
    "canonc/src/mangled.can: Actuals & Expected & Formals & Given -> Inferred",
    "canonc/src/mangled.can: Actuals & Expecting & Formals & Gathered & Giving -> Unified",
    "canonc/src/mangled.can: Actuals & Formals & Types -> Substituted",
    "canonc/src/mangled.can: Named & Typedef -> Specialized",
    "canonc/src/retyped.can: Actuals & Formals & Type -> Retyped",
    // canonc's stream fusion: an Unfolded followed by a Take takes the
    // bound as its own argument, so an infinite unfold stops.
    "canonc/src/lowered.can: Call & Steps -> Fused",
    "canonc/src/lowered.can: Steps -> Fused",
    // canonc's lambda hoisting: a lambda handed to a function-typed input
    // becomes a carrier type, and the tree is rewritten around it.
    "canonc/src/hoisted.can: Arm & Rewrite -> Rearm",
    "canonc/src/hoisted.can: Body & Rewrite -> Rebodied",
    "canonc/src/hoisted.can: Captures & Carrier & Catalog & Items & Site -> Spawned",
    "canonc/src/hoisted.can: Carrier & Inputs & Items -> Swapping",
    "canonc/src/hoisted.can: Pieces & Rewrite -> Respooled",
    "canonc/src/hoisted.can: Expr & Rewrite -> Rewritten",
    "canonc/src/hoisted.can: Expr & Rewrite -> Unveiled",
    "canonc/src/hoisted.can: Catalog & Gathered & Items & Sites -> Lifts",
    "canonc/src/hoisted.can: Items & Sites -> Planted",
    "canonc/src/hoisted.can: Items -> Hoisted",
    "canonc/src/hoisted.can: Rewrite & Step -> Moved",
    "canonc/src/hoisted.can: Call & Rewrite -> Swapped",
    // A WIT binding canonc implements itself gets its body rewritten.
    "canonc/src/wired.can: Items -> Wired",
    // A program that calls an extern gets its function indices moved past
    // the extra imports: each body is rewritten with its calls renumbered.
    "canonc/src/relocated.can: Bodies & Externs -> Relocated",
    "canonc/src/relocated.can: Caret & Code & Externs & Traced -> Retraced",
    "canonc/src/relocated.can: Caret & Code & Stop & Traced -> Transcribed",
    "canonc/src/relocated.can: Leb & Traced -> Extended",
    "canonc/src/relocated.can: Code & Externs -> Rebased",
    "canonc/src/relocated.can: Code & Externs -> Rehomed",
    // A program that reads or writes files, serves HTTP, sends a request
    // or opens a socket gets those helpers' real bodies in place of their
    // stubs, and their externs imported.
    "canonc/src/relocated.can: Bodies & Externs -> Connected",
    "canonc/src/relocated.can: Bodies & Externs -> Dialed",
    "canonc/src/relocated.can: Bodies & Externs -> Equipped",
    "canonc/src/relocated.can: Heard -> Dialing",
    "canonc/src/relocated.can: Heard -> Filing",
    "canonc/src/relocated.can: Bodies & Externs -> Outfitted",
    "canonc/src/relocated.can: Heard -> Hosted",
    "canonc/src/relocated.can: Heard -> Reaching",
    "canonc/src/relocated.can: Bodies & Externs -> Directed",
    "canonc/src/relocated.can: Bodies & Externs -> Foldered",
    "canonc/src/relocated.can: Bodies & Externs -> Furnished",
    "canonc/src/relocated.can: Heard -> Moving",
    // canonc's lowering: what an expression compiles to is new code after
    // the code it was handed, a list lambda inlined as its loop.
    "canonc/src/looped.can: Arrow & Bindings & Code & Loading & Lowered & Scope & Seeded -> Accumulating",
    "canonc/src/looped.can: Arrow & Code & Lowered & Scope & Seeded -> Folding",
    "canonc/src/looped.can: Arrow & Code & Lowered & Scope & Seeded -> Unfolding",
    "canonc/src/looped.can: Arrow & Code & Lowered & Scope -> Filtering",
    "canonc/src/looped.can: Arrow & Code & Lowered & Scope -> Mapping",
    "canonc/src/lowered.can: Lowered & Scope -> Delivered",
    "canonc/src/lowered.can: Named & Op & Scope -> Titled",
    // canonc's walks over the program: each gives back what it gathered, the
    // names filed, the bodies assembled, or those the entry reaches.
    "canonc/src/catalog.can: Gathered & Item & Roster -> Registered",
    "canonc/src/pruned.can: Assembly & Catalog & Items -> Pruned",
    "canonc/src/pruned.can: Assembly & Gathered & Live -> Audited",
    "canonc/src/wasm.can: Arrow & Assembly & Catalog & Gathered & Items & Lowered -> Grafted",
    "canonc/src/wasm.can: Assembly & Catalog & Gathered & Item & Items & Lowereds -> Grafted",
    "canonc/src/wasm.can: Assembly & Catalog & Gathered & Items & Lowereds -> Assembled",
    "canonc/src/wasm.can: Catalog & Cursor & Items & Wishes -> Widened",
    // A declaration without its units among its conditions, and those units.
    "canonc/src/written/gauged.can: Item -> Gauged",
    "canonc/src/written/gauged.can: Node & Yardsticks -> Yardage",
    "canonc/src/written/gauged.can: Sides & Subject & Yardsticks -> Yardage",
    "canonc/src/written/gauged.can: Yardsticks -> Tens",
    // canonc's reader: `A = B` is a comparison or a value given a name by
    // where it stands, which is told once the node around it is read.
    "canonc/src/written/parsed.can: Laws & Node & Passage -> Written",
    "canonc/src/written/parsed.can: Node -> Asserted",
    "canonc/src/written/parsed.can: Node -> Equality",
    "canonc/src/written/parsed.can: Node -> Fresh",
    "canonc/src/written/parsed.can: Node -> Kept",
    "canonc/src/written/parsed.can: Node -> Plain",
    "canonc/src/written/parsed.can: Node -> Settled",
    // The parts of a type are laid out in order.
    "canonc/src/written/laid.can: Node -> Neat",
    // What a declaration stands for is a new tree beside the one read: a
    // condition where it does not hold, some nodes exchanged for others.
    "canonc/src/written/contrary.can: Node -> Contrary",
    "canonc/src/written/expanded.can: Item & Registry -> Restated",
    "canonc/src/written/expanded.can: Node & Swaps -> Replaced",
    "canonc/src/written/swap.can: Law & Swaps -> Rule",
    "canonc/src/written/swap.can: Node & Swaps -> Swapped",
    "canonc/src/written/swap.can: Node & Swaps -> Rebuilt",
    // What is asked of a table is said by the passages the table stands for.
    "canonc/src/tables/tabled.can: Glossary & Law & Passage & Scope -> Broadened",
    "canonc/src/tables/tabled.can: Glossary & Passage & Scope -> Tabled",
    "canonc/src/tables/told.can: Glossary & Node & Scope -> Reread",
    "canonc/src/tables/told.can: Glossary & Node & Scope -> Told",
    // What an address asks for is gathered on the way: each of these takes
    // it one step further, or gives an expression as the address reads it.
    // Its answer is then built the same way, one step after another.
    "canonc/src/addresses/bids.can: Bid & Node -> Secured",
    "canonc/src/addresses/carried.can: Kinds & Title & Trip -> Related",
    "canonc/src/addresses/carried.can: Node & Trip -> Borne",
    "canonc/src/addresses/carried.can: Nodes & Trip -> Carried",
    "canonc/src/addresses/carried.can: Title & Trip -> Borne",
    "canonc/src/addresses/carried.can: Trip -> Opened",
    "canonc/src/addresses/composed.can: Item & Swaps -> Fitted",
    "canonc/src/addresses/dispatched.can: Errand & Mime & Node & Status -> Couched",
    "canonc/src/addresses/enquiry.can: Spots & Trip -> Fetched",
    "canonc/src/addresses/enquiry.can: View -> Rounded",
    "canonc/src/addresses/enquiry_test.can: Expanded & Items & Tale -> Gone",
    "canonc/src/addresses/enquiry_test.can: Glossary & Item & Tale -> Added",
    "canonc/src/addresses/enquiry_test.can: Glossary & Passage & Tale -> Enquired",
    "canonc/src/addresses/gist.can: Gist & Law & Outcomes & View -> Assayed",
    "canonc/src/addresses/gist.can: Gist & Laws & Outcomes & View -> Amassing",
    "canonc/src/addresses/gist.can: Law & View -> Hinged",
    "canonc/src/addresses/gist.can: Law & View -> Retimed",
    "canonc/src/addresses/perusal.can: Passage & Rebuffs -> Perusing",
    "canonc/src/addresses/renewal.can: Bit & IsEven & Law & Title -> Mended",
    "canonc/src/addresses/renewal.can: IsEven & Law -> Eased",
    "canonc/src/addresses/renewal.can: Node & Title & View -> Remodelled",
    "canonc/src/addresses/renewal.can: Node & Title & View -> Unmade",
    "canonc/src/addresses/service.can: Address & Entrance & Glossary & Tour -> Hosted",
    "canonc/src/addresses/service.can: Enquiry -> Briefing",
    "canonc/src/addresses/service.can: Entrance & Glossary & Tour -> Visited",
    "canonc/src/addresses/service.can: Entrances & Glossary & Tour -> Toured",
    "canonc/src/addresses/settlement.can: Bids & Bindings & Drawing & Errand -> Drawn",
    "canonc/src/addresses/settlement.can: Glossary & Kit & Laws -> Fitout",
    "canonc/src/addresses/shelving.can: Ledger & Node & Title -> Stowed",
    "canonc/src/addresses/stages.can: Items & Luggage & Voyage -> Onset",
    "canonc/src/addresses/stages.can: Proof & Voyage -> Proofed",
    "canonc/src/addresses/stages.can: Reading & Souvenir & Voyage -> Skimmed",
    "canonc/src/addresses/stages.can: Spot & Voyage -> Latched",
    "canonc/src/addresses/stages.can: Step & Voyage -> Stepped",
    "canonc/src/addresses/step.can: Glossary & Node & Title -> Perused",
    "canonc/src/addresses/tested.can: Status & Title & Trip -> Tested",
    "canonc/src/addresses/timed.can: Node & View -> Timed",
    "canonc/src/addresses/trip.can: Key & Node & Query & Row & Trip -> Sought",
    "canonc/src/addresses/trip.can: Ledger & Query & Row & Spot & Trip -> Sought",
    "canonc/src/addresses/trip.can: Query & Row & Spot & Trip -> Sought",
    "canonc/src/addresses/trip.can: Reading & Trip -> Lengthened",
    "canonc/src/addresses/trip.can: Title & View -> Broader",
    "canonc/src/addresses/versed.can: Glossary & Items -> Versed",
    "canonc/src/addresses/walked.can: Asked & Trip & Turn -> Keyed",
    "canonc/src/addresses/walked.can: Key & Row & Trip -> Declaring",
    "canonc/src/addresses/walked.can: Node & Trip & Turn -> Crossed",
    "canonc/src/addresses/walked.can: Segments & Trip & Turn -> Walked",
    // What a law says is read off one term and put into another, and the
    // program it gives is found in steps: each is what it was read from.
    "canonc/src/solved/abacus.can: Carrier & Enumerand & Precepts & Task -> Heard",
    "canonc/src/solved/acquaintance.can: Acquaintance & Acquaintances & Title -> Mannered",
    "canonc/src/solved/acquaintance.can: Acquaintances & Cue & Title -> Livery",
    "canonc/src/solved/acquaintance.can: Acquaintances & Holdouts & Retainers & Title -> Kinfolk",
    "canonc/src/solved/acquaintance.can: Acquaintances & Retainers & Text & Title -> Enrollees",
    "canonc/src/solved/acquaintance.can: Acquaintances & Sketches & Title -> Emblazoned",
    "canonc/src/solved/acquaintance.can: Acquaintances & Townsfolk -> Naturalised",
    "canonc/src/solved/argued.can: Expr & Title -> Argued",
    "canonc/src/solved/bounded.can: Interval & Limit & Precept & Task -> Tightened",
    "canonc/src/solved/bounded.can: Interval & Precepts & Task -> Tapered",
    "canonc/src/solved/branched.can: Arms & Expr -> Branched",
    "canonc/src/solved/bridged.can: Types -> Admissions",
    "canonc/src/solved/chosen.can: Affirmation & Expr & Negation -> Chosen",
    "canonc/src/solved/clause.can: Arguments & Clause & Docked & Inlets -> Boarded",
    "canonc/src/solved/clause.can: Bay & Clause & Title -> Flagged",
    "canonc/src/solved/clause.can: Expr -> Quested",
    "canonc/src/solved/conjecture.can: Expr & Label & Rank & Statement -> Refleshed",
    "canonc/src/solved/conjecture.can: Expr & Label & Rank & Statements -> Embodying",
    "canonc/src/solved/conjecture.can: Precepts & Task -> Pertaining",
    "canonc/src/solved/cradled.can: Expr & Occupancy & Type & Vacancy -> Cradled",
    "canonc/src/solved/defined.can: Defining & Rulebook & Task -> Rewound",
    "canonc/src/solved/disguised.can: Arguments & Costumes -> Shrouded",
    "canonc/src/solved/disguised.can: Arm & Costumes -> Camouflaged",
    "canonc/src/solved/disguised.can: Arrow & Costumes -> Swathed",
    "canonc/src/solved/disguised.can: Costumes & Expr -> Robed",
    "canonc/src/solved/disguised.can: Costumes & Item -> Cloaked",
    "canonc/src/solved/disguised.can: Costumes & Operand -> Decked",
    "canonc/src/solved/disguised.can: Costumes & Pieces -> Mantled",
    "canonc/src/solved/disguised.can: Costumes & Shape -> Reshaped",
    "canonc/src/solved/disguised.can: Costumes & Statements -> Disguised",
    "canonc/src/solved/disguised.can: Costumes & Step -> Hooded",
    "canonc/src/solved/disguised.can: Costumes & Type -> Attired",
    "canonc/src/solved/disguised.can: Costumes & Types -> Arrayed",
    "canonc/src/solved/dispatched.can: Bay & Clauses & Title -> Eased",
    "canonc/src/solved/exponentiated.can: Exponential & Precepts -> Floors",
    "canonc/src/solved/exponentiated.can: Expr & Title -> Doubled",
    "canonc/src/solved/exponentiated.can: Expr -> Wellspring",
    "canonc/src/solved/extremity.can: Clues & Vein -> Trail",
    "canonc/src/solved/extremity.can: Clues -> Repeated",
    "canonc/src/solved/extremity.can: Precepts & Task -> Plainest",
    "canonc/src/solved/grammar/deciphered.can: Edict -> Volte",
    "canonc/src/solved/grammar/deciphered.can: Edicts -> Hoarseness",
    "canonc/src/solved/grammar/ebbs.can: Backlog & Bygone & Ebb & Ebbs & Primers -> Receded",
    "canonc/src/solved/grammar/ebbs.can: Bygone & Stopovers -> Unsighted",
    "canonc/src/solved/grammar/ebbs.can: Ebb & Footfall & Stopover -> Waned",
    "canonc/src/solved/grammar/ebbs.can: Ebbs & Edicts & Primers -> Ebbed",
    "canonc/src/solved/grammar/ebbs.can: Ebbs & Edicts & Primers -> Slackened",
    "canonc/src/solved/grammar/foliage.can: Champion & Litmus & Mask & Quandary -> Triumph",
    "canonc/src/solved/grammar/foliage.can: Mask & Quandary & Sentences -> Broached",
    "canonc/src/solved/grammar/foliage.can: Mask & Quandary & Sentences -> Pondering",
    "canonc/src/solved/grammar/foliage.can: Sentence & Upstart -> Superseded",
    "canonc/src/solved/grammar/footfall.can: Footfall & Overtaking -> Converged",
    "canonc/src/solved/grammar/footfall.can: Footstep & Footsteps -> Regrouped",
    "canonc/src/solved/grammar/footfall.can: Footstep & Pace -> Ampler",
    "canonc/src/solved/grammar/morsel.can: Locution -> Appeals",
    "canonc/src/solved/grammar/morsel.can: Locution -> Reversal",
    "canonc/src/solved/grammar/morsel.can: Morsel -> Mirrored",
    "canonc/src/solved/grammar/primers.can: Bundles & Openings -> Consolidated",
    "canonc/src/solved/grammar/primers.can: Edicts & Primers -> Matured",
    "canonc/src/solved/grammar/primers.can: Edicts & Primers -> Rerun",
    "canonc/src/solved/grammar/primers.can: Follow & Primer -> Alternated",
    "canonc/src/solved/grammar/primers.can: Follow & Primer -> Protracted",
    "canonc/src/solved/grammar/primers.can: Primer -> Repeatable",
    "canonc/src/solved/grammar/recitative.can: Booty & Expr & Interpreter & Locus & Loners -> Elsewise",
    "canonc/src/solved/grammar/signposts.can: Bay & Edict & Excursion & Primers & Statutes -> Expedition",
    "canonc/src/solved/grammar/signposts.can: Excursion & Sightings -> Prolonged",
    "canonc/src/solved/grammar/swaths.can: Neighbour & Swaths -> Overlapped",
    "canonc/src/solved/grammar/swaths.can: Neighbour & Swaths -> Whetted",
    "canonc/src/solved/grammar/swaths.can: Supplement & Swaths -> Overlapped",
    "canonc/src/solved/grammar/swaths.can: Supplement & Swaths -> Whetted",
    "canonc/src/solved/grammar/swaths.can: Swaths -> Unlit",
    "canonc/src/solved/handover.can: Expr & Task -> Accrued",
    "canonc/src/solved/handover.can: Expr & Title -> Unlisted",
    "canonc/src/solved/handover.can: Expr -> Lopped",
    "canonc/src/solved/hunt.can: Augend & Title & Totality -> Opposed",
    "canonc/src/solved/hunt.can: Hunt & Types -> Party",
    "canonc/src/solved/imaged.can: Portrait & Precept & Task -> Portrayed",
    "canonc/src/solved/imaged.can: Portrait & Precepts & Task -> Portraits",
    "canonc/src/solved/marked.can: Arm & Marks -> Badged",
    "canonc/src/solved/marked.can: Expr & Marks -> Marked",
    "canonc/src/solved/marked.can: Marks & Pieces -> Strewn",
    "canonc/src/solved/marked.can: Marks & Step -> Trodden",
    "canonc/src/solved/marked.can: Marks & Texts -> Unbound",
    "canonc/src/solved/measuring.can: Expr & Number & Title -> Measuring",
    "canonc/src/solved/mirror/blazon.can: Blazon & IsManifold & Pieces & Rulebook & Task -> Emblazonry",
    "canonc/src/solved/mirror/bulletin.can: Courier & Expr & Footpace & Postmark -> Rehearsal",
    "canonc/src/solved/mirror/bulletin.can: Courier & Expr & Footpace -> Digested",
    "canonc/src/solved/mirror/bulletin.can: Courier & Expr & Windfall -> Consummated",
    "canonc/src/solved/mirror/bulletin.can: Expr & Title -> Accosted",
    "canonc/src/solved/mirror/missive.can: Missive & Notion & Rulebook & Task & Title & Wardrobe -> Inlaid",
    "canonc/src/solved/mirror/missive.can: Missive & Pieces & Rulebook & Task & Title & Wardrobe -> Epistle",
    "canonc/src/solved/mirror/missive.can: Missive & Text -> Dictation",
    "canonc/src/solved/mirror/nestled.can: Locution & Title -> Undisturbed",
    "canonc/src/solved/mirror/nestled.can: Pedigree & Sketch & Title & Wardrobe -> Engrafted",
    "canonc/src/solved/mirror/nestled.can: Pedigree & Sketches & Title & Wardrobe -> Grafts",
    "canonc/src/solved/mirror/rereading.can: Notion & Title -> Umbrella",
    "canonc/src/solved/mirror/reversion.can: Blazon & Partage & Task -> Warranted",
    "canonc/src/solved/notion.can: Match & Notion -> Forked",
    "canonc/src/solved/notion.can: Notion & Title -> Part",
    "canonc/src/solved/nucleus.can: Notion -> Nucleus",
    "canonc/src/solved/numeral/apportioned.can: Apportionment & Fellow -> Honed",
    "canonc/src/solved/numeral/coefficient.can: Coefficient & Fellow -> Intensified",
    "canonc/src/solved/numeral/coefficient.can: Coefficient & Fellow -> Merger",
    "canonc/src/solved/numeral/coefficient.can: Coefficient -> Positively",
    "canonc/src/solved/numeral/consequence.can: Consequence & Fed -> Served",
    "canonc/src/solved/numeral/consequence.can: Consequence & Quantity -> Heaped",
    "canonc/src/solved/numeral/course.can: Branching & Breadth & Charted & Prior & Quest -> Forked",
    "canonc/src/solved/numeral/course.can: Branching & Breadth & Charted & Quest -> Explored",
    "canonc/src/solved/numeral/course.can: Challenger & Champions -> Promoted",
    "canonc/src/solved/numeral/course.can: Charted & Figure & Prior & Sequel -> Twinned",
    "canonc/src/solved/numeral/course.can: Courses & Figure & Former -> Splices",
    "canonc/src/solved/numeral/course.can: Figures -> Champions",
    "canonc/src/solved/numeral/course.can: Ordinal & Polynomial & Stuffing -> Filled",
    "canonc/src/solved/numeral/course.can: Outlook & Simplified & Yield -> Resprouted",
    "canonc/src/solved/numeral/derivation.can: Breadth & Duty & Errand & Marking & Plans & Pursuit & Radix -> Hunted",
    "canonc/src/solved/numeral/derivation.can: Breadth & Duty & Errands & Plans & Pursuit & Radix -> Chased",
    "canonc/src/solved/numeral/derivation.can: Breadth & Duty & Laureates & Plans & Radix & Tag -> Concluded",
    "canonc/src/solved/numeral/derivation.can: Breadth & Duty & Laureates & Pursuit & Radix -> Captured",
    "canonc/src/solved/numeral/derivation.can: Breadth & Duty & Plans & Radix & Searched -> Enlarged",
    "canonc/src/solved/numeral/derivation.can: Breadth & Duty & Plans & Radix & Tag -> Derivation",
    "canonc/src/solved/numeral/derivation.can: Duty & Polynomial -> Highs",
    "canonc/src/solved/numeral/derivation.can: Laureates & Pursuit -> Bagged",
    "canonc/src/solved/numeral/derivation.can: Ordinal & Plans -> Shed",
    "canonc/src/solved/numeral/derivation.can: Places & Venue -> Settling",
    "canonc/src/solved/numeral/derivation.can: Residues -> Ranked",
    "canonc/src/solved/numeral/derivation.can: Slot & Span -> Broadened",
    "canonc/src/solved/numeral/dossier.can: Dossier & Residue -> Remarked",
    "canonc/src/solved/numeral/is-allowed.can: Known & Multiplicands -> Usages",
    "canonc/src/solved/numeral/numerals.can: Campaign & Commission & Plans -> Tackled",
    "canonc/src/solved/numeral/numerals.can: Campaign & Queue & Radix -> Relaunched",
    "canonc/src/solved/numeral/numerals.can: Campaign & Queue & Radix -> Waged",
    "canonc/src/solved/numeral/numerals.can: Comer & Queued -> Lodged",
    "canonc/src/solved/numeral/numerals.can: Commissions -> Queued",
    "canonc/src/solved/numeral/numerals.can: Commissions -> Unfounded",
    "canonc/src/solved/numeral/numerals.can: Headings & Ordinal -> Entitled",
    "canonc/src/solved/numeral/peelings.can: Arranged & Known & Quest & Scalars -> Accrued",
    "canonc/src/solved/numeral/peelings.can: Figure & Stake -> Shifted",
    "canonc/src/solved/numeral/peelings.can: Figures & Known & Quest -> Chained",
    "canonc/src/solved/numeral/peelings.can: Known & Monomial & Quest & Scalars -> Tacked",
    "canonc/src/solved/numeral/peelings.can: Polynomial & Quest -> Lower",
    "canonc/src/solved/numeral/peelings.can: Polynomial & Quest -> Upper",
    "canonc/src/solved/numeral/peelings.can: Polynomial -> Arranged",
    "canonc/src/solved/numeral/polynomial.can: Addend & Polynomial & Times -> Amassed",
    "canonc/src/solved/numeral/polynomial.can: Addend & Polynomial -> Multiplied",
    "canonc/src/solved/numeral/polynomial.can: Arrival & Polynomial -> Swollen",
    "canonc/src/solved/numeral/polynomial.can: Divisor & Polynomial -> Divided",
    "canonc/src/solved/numeral/polynomial.can: Figures & Novel -> Ranged",
    "canonc/src/solved/numeral/polynomial.can: Monomial & Partner -> Compounded",
    "canonc/src/solved/numeral/polynomial.can: Polynomial & Substitutes -> Replaced",
    "canonc/src/solved/numeral/quest.can: Known & Polynomial & Quest -> Simplified",
    "canonc/src/solved/numeral/quest.can: Radix & Span -> Lifted",
    "canonc/src/solved/numeral/renditions.can: Figure & Polynomial & Stride -> Slackened",
    "canonc/src/solved/numeral/sample.can: Addition & Reckoning -> Accumulated",
    "canonc/src/solved/numeral/sample.can: Addition & Reckoning -> Compounding",
    "canonc/src/solved/numeral/sample.can: Near -> Distinctly",
    "canonc/src/solved/numeral/sample.can: Samples & Tokens -> Strewn",
    "canonc/src/solved/numeral/scripted.can: Alias & Head & Place -> Renamed",
    "canonc/src/solved/numeral/scripted.can: Alias & Scripted -> Rechristened",
    "canonc/src/solved/numeral/scripted.can: Expr & Figure & Script & Slot -> Dressed",
    "canonc/src/solved/numeral/scripted.can: Expr & Figure & Script -> Closed",
    "canonc/src/solved/numeral/scripted.can: Expr & IsFront -> Glance",
    "canonc/src/solved/numeral/scripted.can: Expr & IsFront -> Hindered",
    "canonc/src/solved/numeral/scripted.can: Expr & Scripted & Tail -> Balloted",
    "canonc/src/solved/numeral/scripted.can: Expr & Scripted & Tail -> Sundered",
    "canonc/src/solved/numeral/scripted.can: Fork & Heads & Script & Scripted -> Decided",
    "canonc/src/solved/numeral/scripted.can: Fork & Heads & Script & Scripted -> Hewn",
    "canonc/src/solved/numeral/scripted.can: Fork & Heads -> Displaced",
    "canonc/src/solved/numeral/searched.can: Charted & Duty & Plans & Radix & Samples & Searched -> Screened",
    "canonc/src/solved/numeral/searched.can: Contestant & Searched -> Crowned",
    "canonc/src/solved/numeral/searched.can: Cost & Load & Plans & Searched -> Judged",
    "canonc/src/solved/numeral/searched.can: Course & Duty & Plans & Radix & Samples & Searched -> Assessed",
    "canonc/src/solved/numeral/searched.can: Span & Wider -> Narrower",
    "canonc/src/solved/numeral/signs.can: Figure & Stake -> Undercut",
    "canonc/src/solved/numeral/signs.can: Outlook & Polynomial & Yield -> Outpeeled",
    "canonc/src/solved/numeral/signs.can: Outlook & Polynomial & Yield -> Unsheathed",
    "canonc/src/solved/numeral/signs.can: Winner & Yield -> Merged",
    "canonc/src/solved/numeral/yield.can: Allotments & Clauses -> Portioned",
    "canonc/src/solved/numeral/yield.can: Choices & Content -> Amplified",
    "canonc/src/solved/numeral/yield.can: Clauses & Duty & Ordinal & Outlook & Remnant & Yield -> Pressed",
    "canonc/src/solved/numeral/yield.can: Coefficient & Content -> Gauge",
    "canonc/src/solved/numeral/yield.can: Duty & Group & Multiplicands & Outlook & Trying -> Advanced",
    "canonc/src/solved/numeral/yield.can: Duty & Multiplicands -> Lined",
    "canonc/src/solved/numeral/yield.can: Duty & Ordinal & Outlook & Trying & Yield -> Engaged",
    "canonc/src/solved/numeral/yield.can: IsSigned & Ordinal & Outlook & Polynomial & Yield -> Enlisted",
    "canonc/src/solved/numeral/yield.can: IsSigned & Outlook & Polynomial & Yield -> Canvassed",
    "canonc/src/solved/numeral/yield.can: Marking & Yield -> Memorized",
    "canonc/src/solved/numeral/yield.can: Outlook & Peeling & Yield -> Remitted",
    "canonc/src/solved/numeral/yield.can: Outlook & Peeling & Yield -> Unreeled",
    "canonc/src/solved/numeral/yield.can: Outlook & Polynomial & Yield -> Unrolled",
    "canonc/src/solved/numeral/yield.can: Outlook -> Wearied",
    "canonc/src/solved/numeral/yield.can: Trying & Winnings -> Gained",
    "canonc/src/solved/numeral/yield.can: Unison & Winner & Yield -> Prefixed",
    "canonc/src/solved/overture.can: Abaci & Overture & Rulebook -> Totalled",
    "canonc/src/solved/overture.can: Extremity & Overture & Task -> Crested",
    "canonc/src/solved/overture.can: Overture & Rulebook & Task -> Heightened",
    "canonc/src/solved/overture.can: Overture & Rulebook & Tasks -> Ascended",
    "canonc/src/solved/overture.can: Overture & Rulebook & Tasks -> Extolled",
    "canonc/src/solved/overture.can: Overture & Rulebook & Tasks -> Tabulated",
    "canonc/src/solved/overture.can: Overture & Rulebook -> Surmounted",
    "canonc/src/solved/perusal.can: IsBare & Outlay & Perusal & Petition & Precept -> Perused",
    "canonc/src/solved/perusal.can: Outlay & Perusal & Petition & Precept -> Strode",
    "canonc/src/solved/perusal.can: Outlay & Perusal & Precept -> Leafed",
    "canonc/src/solved/perusal.can: Outlay & Perusal & Precepts -> Skimmed",
    "canonc/src/solved/perusal.can: Place & Slots -> Uplifted",
    "canonc/src/solved/potency.can: Exponential & Precepts & Title -> Additive",
    "canonc/src/solved/potency.can: Notion & Title -> Bared",
    "canonc/src/solved/progress.can: Finding & Progress & Task -> Bolstered",
    "canonc/src/solved/progress.can: Finding & Progress -> Furthered",
    "canonc/src/solved/progress.can: Precepts & Ranks -> Unanswered",
    "canonc/src/solved/progress.can: Progress & Rulebook & Tasks -> Commenced",
    "canonc/src/solved/progress.can: Progress & Rulebook & Tasks -> Engraved",
    "canonc/src/solved/progress.can: Progress & Rulebook & Tasks -> Revisited",
    "canonc/src/solved/progress.can: Progress & Rulebook -> Culminated",
    "canonc/src/solved/put.can: Expr & Original & Replacement -> Put",
    "canonc/src/solved/put.can: Operand & Original & Replacement -> Reworked",
    "canonc/src/solved/put.can: Original & Pieces & Replacement -> Rehung",
    "canonc/src/solved/put.can: Original & Replacement & Step -> Resituated",
    "canonc/src/solved/quill/calligraphy.can: Arguments & Expr & Task -> Spellout",
    "canonc/src/solved/quill/calligraphy.can: Expr & Shrinkage -> Shrunk",
    "canonc/src/solved/quill/etching.can: Exempt & Expr & Number & Title -> Unless",
    "canonc/src/solved/quill/etching.can: Expr & Number -> Paced",
    "canonc/src/solved/quill/etching.can: Expr & Stylus & Vastness -> Sieved",
    "canonc/src/solved/quill/imprint.can: Cue & Fillings & Pigments -> Blotted",
    "canonc/src/solved/quill/imprint.can: Pigments & Text -> Blotted",
    "canonc/src/solved/quill/nibs.can: Expr & Nibs -> Serif",
    "canonc/src/solved/quill/nibs.can: Expr & Number -> Nudged",
    "canonc/src/solved/quill/stylus.can: Styli & Stylus -> Burnished",
    "canonc/src/solved/quill/transcription.can: Bay & Stanzas & Strait -> Doublets",
    "canonc/src/solved/quill/transcription.can: Stanza & Stanzas & Strait -> Rivals",
    "canonc/src/solved/quill/transcription.can: Stanza & Straits -> Reaped",
    "canonc/src/solved/quill/transcription.can: Stanza & Title & Vista -> Panorama",
    "canonc/src/solved/quill/transcription.can: Stanzas & Title & Vista -> Overlaid",
    "canonc/src/solved/quill/volumen.can: Gravure & Task & Verset & Volumen -> Colophon",
    "canonc/src/solved/quill/volumen.can: Muster & Ration & Rulebook & Serial & Task & Volumen -> Bookbinding",
    "canonc/src/solved/quill/volumen.can: Stanza & Stanzas -> Shelfmarked",
    "canonc/src/solved/refracted.can: Arguments & Expr & Task -> Lens",
    "canonc/src/solved/refracted.can: Atom & Glass & Precepts & Prism & Task -> Prisms",
    "canonc/src/solved/refracted.can: Expr & Notion -> Husk",
    "canonc/src/solved/refracted.can: Notion -> Rind",
    "canonc/src/solved/reproof.can: IsWithin & Texts -> Recitation",
    "canonc/src/solved/reproof.can: Onus & Rank & Statement -> Shouldered",
    "canonc/src/solved/reproof.can: Onus & Rank & Statements -> Shouldered",
    "canonc/src/solved/rulebook.can: Acquaintance & Learned & Title -> Encountered",
    "canonc/src/solved/rulebook.can: Acquaintances & Learned & Texts -> Schooled",
    "canonc/src/solved/rulebook.can: Item & Learned & Limits & Sketches & Title -> Acquainted",
    "canonc/src/solved/rulebook.can: Item & Lexicon & Text -> Entered",
    "canonc/src/solved/rulebook.can: Lexicon & Type -> Alias",
    "canonc/src/solved/rulebook.can: Lexicon & Type -> Rooted",
    "canonc/src/solved/sketch/archivist.can: Chronicle & Tailor & Task -> Annotated",
    "canonc/src/solved/sketch/archivist.can: Rulebook & Tailor & Task -> Chronicled",
    "canonc/src/solved/sketch/archivist.can: Rulebook & Tailor & Tasks -> Archivist",
    "canonc/src/solved/sketch/atelier.can: Atelier & Depositions & Familiars & Provisos & Ranks & Rulebook & Task & Umbrage & Wardrobe -> Ministered",
    "canonc/src/solved/sketch/atelier.can: Atelier & Depositions & Ranks & Rulebook & Task & Wardrobe -> Garbed",
    "canonc/src/solved/sketch/atelier.can: Atelier & Provisos & Ranks & Swaths & Task -> Groomed",
    "canonc/src/solved/sketch/atelier.can: Atelier & Rulebook & Task & Wardrobe -> Garbed",
    "canonc/src/solved/sketch/atelier.can: Atelier & Rulebook & Tasks & Wardrobe -> Upholstered",
    "canonc/src/solved/sketch/atelier.can: Bundles & Sketches -> Unmatched",
    "canonc/src/solved/sketch/bequeathed.can: Atelier & Provisos & Rulebook & Task & Umbrage & Wardrobe -> Bequeathed",
    "canonc/src/solved/sketch/bequeathed.can: Atelier & Rulebook & Task & Wardrobe -> Bequeathed",
    "canonc/src/solved/sketch/braided.can: Locution & Preamble & Title -> Spiral",
    "canonc/src/solved/sketch/cipher.can: Adjunct & Stints -> Tiered",
    "canonc/src/solved/sketch/cipher.can: Stints -> Tiered",
    "canonc/src/solved/sketch/countdown.can: Digital & Expr & Task -> Embarking",
    "canonc/src/solved/sketch/countdown.can: Digital & Expr & Task -> Proffered",
    "canonc/src/solved/sketch/decrypting.can: Expr & Footpace & Fumble & Gripe & Hoarded -> Decrypting",
    "canonc/src/solved/sketch/deposition.can: Expr & Task -> Disrobed",
    "canonc/src/solved/sketch/gradient.can: Conjunct & Gradient & Numerator -> Superposed",
    "canonc/src/solved/sketch/gradient.can: Newcoming & Pitches -> Steepened",
    "canonc/src/solved/sketch/harvest.can: Byname & Expr & IsBytewide & Task -> Scooped",
    "canonc/src/solved/sketch/harvest.can: Cavity & Harvest & Rulebook & Sobriquet & Task -> Garnering",
    "canonc/src/solved/sketch/harvest.can: Cue & Harvest & Rulebook & Sobriquet & Task -> Harvested",
    "canonc/src/solved/sketch/inscription.can: Expr & Title -> Inscription",
    "canonc/src/solved/sketch/medley.can: Headcount & Sketches -> Beheaded",
    "canonc/src/solved/sketch/muster.can: Notion & Title -> Disclosed",
    "canonc/src/solved/sketch/necklace.can: Refrain & Rosary & Rulebook & Sketch & Title & Wardrobe -> Stringing",
    "canonc/src/solved/sketch/necklace.can: Refrain & Rulebook & Sketch & Title & Trinkets & Wardrobe -> Beading",
    "canonc/src/solved/sketch/oration.can: Arms & Expr -> Finality",
    "canonc/src/solved/sketch/oration.can: Burden & Deposition & Harvest & Rulebook & Sobriquet & Task -> Encumbered",
    "canonc/src/solved/sketch/oration.can: Burden & Depositions & Rulebook & Task -> Unfurled",
    "canonc/src/solved/sketch/oration.can: Expr & Rulebook & Task -> Restyled",
    "canonc/src/solved/sketch/paraded.can: Expr & Titles -> Paraded",
    "canonc/src/solved/sketch/regalia.can: Atelier & Rulebook & Tasks & Wardrobe -> Endowed",
    "canonc/src/solved/sketch/regalia.can: Atelier -> Voluminous",
    "canonc/src/solved/sketch/regalia.can: Edicts & IsAnnounced -> Outspoken",
    "canonc/src/solved/sketch/regalia.can: Edicts & Titles & Wardrobe -> Versicles",
    "canonc/src/solved/sketch/regalia.can: Labels & Tasks -> Commissaries",
    "canonc/src/solved/sketch/rosary.can: Follower & Rosary -> Clasped",
    "canonc/src/solved/sketch/tailor.can: Byteset & Tailor & Title -> Papered",
    "canonc/src/solved/sketch/tailor.can: Depositions & Tailor & Task -> Draped",
    "canonc/src/solved/sketch/tailor.can: Inquiries & Rulebook & Scripts -> Reachable",
    "canonc/src/solved/sketch/tailor.can: Rulebook & Tailor & Task -> Gowned",
    "canonc/src/solved/sketch/tailor.can: Rulebook & Tailor & Tasks -> Donned",
    "canonc/src/solved/sketch/traversing.can: Expr & Footpace & Fumble -> Traversing",
    "canonc/src/solved/slopes.can: Notion & Precepts -> Definitions",
    "canonc/src/solved/slopes.can: Notion & Rulebook & Slopes & Title -> Knoll",
    "canonc/src/solved/slopes.can: Slope & Slopes & Title -> Mingled",
    "canonc/src/solved/solved.can: Acquaintances & Clashes & Statements & Withdrawn -> Unmasked",
    "canonc/src/solved/solved.can: Acquaintances & Costumes -> Incognito",
    "canonc/src/solved/solved.can: Acquaintances & Statements & Withdrawn -> Fabricated",
    "canonc/src/solved/solved.can: Acquaintances & Statements & Withdrawn -> Solved",
    "canonc/src/solved/solved.can: Acquaintances & Statements -> Solved",
    "canonc/src/solved/solved.can: Items & Texts -> Requisites",
    "canonc/src/solved/solved.can: Items & Texts -> Spares",
    "canonc/src/solved/solved.can: Items -> Uniques",
    "canonc/src/solved/solved.can: Statements -> Incumbents",
    "canonc/src/solved/task.can: Type -> Peeled",
    "canonc/src/solved/tile/bisected.can: Expr & Title -> Spanning",
    "canonc/src/solved/tile/bookend.can: Bay & Bookends & Pastures -> Mixup",
    "canonc/src/solved/tile/bookend.can: Bookend & Bookends -> Shored",
    "canonc/src/solved/tile/mosaic.can: Sketch -> Torso",
    "canonc/src/solved/tile/mosaic.can: Slab & Slabs -> Bedded",
    "canonc/src/solved/tile/relic.can: Notion & Task -> Drayage",
    "canonc/src/solved/tile/relic.can: Pieces & Relic & Rulebook & Slab & Task & Title & Trove -> Unearthed",
    "canonc/src/solved/tile/relic.can: Pitch & Strata -> Layered",
    "canonc/src/solved/tile/repealed.can: Expr & Ultimatum -> Dismissal",
    "canonc/src/solved/tile/tiled.can: Mosaics & Progress & Rulebook & Tasks -> Untiling",
    "canonc/src/solved/tile/tiled.can: Mosaics & Progress -> Cemented",
    "canonc/src/solved/tile/tiled.can: Progress & Rulebook -> Tiled",
    "canonc/src/solved/totality.can: Augend & Title & Totality -> Coupled",
    "canonc/src/solved/turned.can: Expr & Title -> Turned",
    "canonc/src/solved/whereabouts.can: Abode & Expr & Lodger -> Fenced",
    "canonc/src/solved/whereabouts.can: Abode & Expr & Lodger -> Roomy",
];

const SCALARS: &[&str] = &["Bool", "Float", "Int", "Nothing", "Text"];

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if path.is_dir() {
            if !name.contains('@') && name != "bindgen" && name != "build" && name != "target" {
                collect(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "can") {
            out.push(path);
        }
    }
}

#[test]
fn every_other_name_for_an_input_is_pinned() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in ["packages", "examples", "docs/src", "canonc/src"] {
        collect(&root.join(dir), &mut files);
    }
    // Names resolve the way the loader resolves them: the file's folder,
    // then the package's other files (`Body = Parsed` in canonc, `Body = String` in the
    // prelude), then the prelude. A package is the parent of a `src/`.
    let prelude = &PathBuf::from("packages/canon");
    let mut modules = Vec::new();
    let mut aliases: HashMap<PathBuf, HashMap<String, Node>> = HashMap::new();
    for path in &files {
        let source = std::fs::read_to_string(path).unwrap();
        let items = parse(&source, 0).unwrap().items;
        let path = path.strip_prefix(root).unwrap().to_path_buf();
        let package = path
            .ancestors()
            .find(|a| a.file_name().is_some_and(|n| n == "src"))
            .and_then(Path::parent)
            .unwrap_or(&path)
            .to_path_buf();
        let folder = path.parent().unwrap_or(&path).to_path_buf();
        for scope in [&package, &folder] {
            let scope = aliases.entry(scope.clone()).or_default();
            for item in &items {
                if let Item::Type(t) = item {
                    scope.insert(t.name.clone(), t.body.clone());
                }
            }
        }
        modules.push((path, [folder, package], items));
    }
    let lookup = |[folder, package]: &[PathBuf; 2], name: &str| -> Option<&Node> {
        let mut scopes = [folder, package, prelude].into_iter();
        scopes.find_map(|scope| aliases.get(scope)?.get(name))
    };
    // The newtype chain from `name`, `name` itself excluded.
    let chain = |package: &[PathBuf; 2], name: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut current = name.to_string();
        for _ in 0..20 {
            match lookup(package, &current).map(|body| &body.kind) {
                Some(Kind::Name(name)) => {
                    current = name.clone();
                    out.push(current.clone());
                }
                _ => break,
            }
        }
        out
    };
    let scalar_rooted = |package: &[PathBuf; 2], name: &str| -> bool {
        let root = chain(package, name)
            .pop()
            .unwrap_or_else(|| name.to_string());
        SCALARS.contains(&root.as_str())
    };

    let mut found = BTreeSet::new();
    for (path, package, items) in &modules {
        for item in items {
            let Item::Passage(passage) = item else {
                continue;
            };
            let Some(answer) = passage.gives() else {
                continue;
            };
            let inputs = passage.inputs.iter().filter_map(Node::head);
            let inputs: Vec<&str> = inputs.collect();
            let hit = chain(package, answer)
                .iter()
                .any(|base| inputs.contains(&&base[..]) && !scalar_rooted(package, base));
            if hit {
                let inputs = inputs.join(" & ");
                found.insert(format!("{}: {inputs} -> {answer}", path.display()));
            }
        }
    }
    let pinned: BTreeSet<String> = PINNED.iter().map(|s| s.to_string()).collect();
    let unpinned: Vec<_> = found.difference(&pinned).collect();
    let stale: Vec<_> = pinned.difference(&found).collect();
    assert!(
        unpinned.is_empty() && stale.is_empty(),
        "passages answering another name for an input:\n  not pinned (a message in disguise? write \
         it `M & T -> T`, or pin it with its reason):\n    {}\n  pinned but gone (drop the pin):\n    {}",
        unpinned.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n    "),
        stale.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n    ")
    );
}
