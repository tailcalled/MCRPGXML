# Grammar (as implemented)

This is the grammar `src/syntax/` actually parses. `docs/LANGUAGE.md` is the design; this file
records the concrete syntax and the choices made where the design or the examples left room.
The parser builds a syntax tree without resolving names or checking types (that is the next
pass), so several rules below say "any X" where the checker will be stricter.

Notation: `x?` optional, `x*` zero or more, `x+` one or more, `a | b` alternatives, `"..."`
literal tokens. `,*` means a comma-separated list with an optional trailing comma.

## Lexical

- Whitespace and comments (`// ...`, `/* ... */`, not nested) can go between any two tokens,
  in markup too.
- `word = [A-Za-z_][A-Za-z0-9_]*`. **Script keywords are reserved** (user decision, LANGUAGE.md
  §2): `import as component fn pub static state let if else for in is while return wait until fork
  parallel cutscene emit on bubble when test style extends enum inherit property choose true false
  none native exclusive queued restarting concurrent` can't be a name in any script position:
  declarations, params, state, functions, locals, loop variables, member names after `.`,
  named arguments, event names, speakers, types.
  The error says so and suggests a rename; the parser then goes on as if it were a name.
  One exception: `on` is a member's name after `.` (`valve.on`: a handler never starts there).
  **Markup names are not affected**: tag names and attribute names may be any word
  (`<area style={...} for="x">`). The template words (`for in if elif else endif endfor pick
  or endpick`, and `weight` after `pick`/`or`) are only special inside `{% %}`.
  The fixed-meaning attributes (`ref id slot style layout`, `on:`) are a checker rule: no
  component may declare a param with those names.
- Numbers: `int = [0-9]+`, `real = [0-9]+ "." [0-9]+` (kept as text: `real` is fixed-point and
  the checker converts it). `1..5` is a range, not a real: the dot must be followed by a digit.
- `duration = part+` with no spaces, `part = (int | real) unit`, `unit = "h" | "m" | "s" | "t"`
  (72000, 1200, 20 and 1 ticks). Units go from largest to smallest, each at most once, and only
  the last part may have decimals: `10t`, `2s`, `1.5s`, `5m`, `1h`, `1m30s`, `1h15m`, `2s10t`,
  `1m2.5s`. The token keeps the text and its length in ticks; a value that isn't a whole number
  of ticks (`0.01s`) is an error, as are a wrong order (`30s1m`), a repeated unit (`1s2s`),
  decimals before the last part and a part with no unit (`1m30`). Each error notes the rule.
- `size = int "x" int` with no space: `7x7`. Any other letters straight after a number are an
  error ("unknown suffix").
- `#id = "#" word` with no space.
- `string = '"' (char | escape | "{" expr "}")* '"'`. Escapes: `\n \{ \} \" \\`. A string is
  verbatim: exactly what is between the quotes, no whitespace collapsing anywhere (user
  decision 2026-11-29). It **can't contain a raw line break**: that is an error (one per
  string, scanning on to the closing quote) suggesting adjacent strings or `\n`. Long text is
  written as adjacent strings, which, as text children, join with nothing in between:
  `<page>"first half, " "second half"</page>`. Each `{expr}` is parsed as an expression and
  kept as a separate part.
- `raw = 'r"' char* '"'`: no escapes, no interpolation, can't contain `"`, may span lines.
- Multi-character punctuation: `{% %} .. ..= == != <= >= += -= -> => || && ??`. `</` and `/>` are
  two tokens each (`<` `/`, `/` `>`).

## Files and declarations

```
file      = item*
item      = import | component | property | style | enum | test | native
import    = "import" string ("as" word)? ";"          // plain string, no interpolation
component = "component" word cparams ("->" type)? "{" markup_root? member* "}"
property  = "inherit" "property" dotted ":" type "=" expr ";"
style     = "style" word ("extends" dotted)? "{" (dotted ":" expr),* "}"
enum      = "enum" word "{" word,* "}"
test      = "test" string "{" markup_root? stmt* "}"

// Built-in signatures. Only the checker's prelude (src/check/prelude.rml) may use these.
native    = "native" ( ("component" | "vanilla") word params "->" type
                     | "fn" dotted params ("->" type)?          // sound(...), Party.say(...)
                     | ("let" | "placement") dotted ":" type    // party: Party, Entity.health: int
                     | "kind" word (":" type)?                  // Area: Region (one parent kind)
                     | "type" word ) ";"

params    = "(" param,* ")"
param     = word ":" type ("=" expr)?
cparams   = "(" (param ",")* (param | ".." word)? ","? ")"     // `..rest` only last, components only
dotted    = word ("." word)*                           // palette.roof, lamp.hollowmere
tagname   = registry ":" word | dotted                  // item:armor_stand, lamp.wayshrine
registry  = "item" | "block" | "entity"

markup_root = element | tmpl_if                         // exactly one
member    = "pub"? "static"? "state" word ":" type "=" expr ";"  // `pub`: readable from outside
          | "pub"? "static"? "let" word ":" type "=" expr ";"    // a read-only value, computed when read
          | "pub"? "static"? policy? "fn" word params ("->" type)? block
          | "static"? policy? "on" word params? block
          | "static"? policy? when                       // a `when` block
          | "for" word "in" expr "{" (policy? when)* "}" // one set of `when`s per element
          | "bubble" word ";"
policy    = "exclusive" | "queued" | "restarting" | "concurrent"  // what overlapping calls do
when      = "when" expr "changes"? block                // each time expr turns true / changes
```

`changes` is not a keyword: it means "on every change" only right after a `when` value, before
the block (`when level changes { }`); anywhere else it is an ordinary name (`when changes { }`
watches a value named `changes`).

`let` and `for` are statements too; inside a block they never end it (error recovery treats
only the unambiguous member starts as the end of a block missing its `}`: `state x:`, `fn f(`,
`pub ...`, `on e {`, `bubble e;`, a policy word).

A policy goes right before `fn`, `on` or `when` (after `pub` and `static`): `pub queued fn f() { }`,
`exclusive on talk { }`, `queued when lit { }`. Anything else after a policy word is an error
saying so. The checker wants one exactly where the code can wait (docs/CHECKER.md).

`static` (LANGUAGE.md §5, "Static members") goes after `pub` and before a policy:
`pub static exclusive fn f() { }`, `static on join(first: bool) { }`, `static state n: int = 0;`.
It goes on `state`, `let`, `fn`, `on` and `when` (not `pub static when`) only; `static for`
is an error saying why (its list is usually `children`, an instance's), and before anything
else (`bubble`) it is an error listing where it goes. `static` is a script keyword.

## Types

```
type      = postfix ("|" postfix)*                      // union, flattened
postfix   = atom "?"*                                   // optional
atom      = "[" type "]" | "ref" atom | dotted          // list, instance, or a name (lamp.Ending)
```

`int`, `real`, `bool`, `text`, `duration` and PascalCase names are all just names here.
`ref` is a word only before another name (`ref Prop`: an element in the world, LANGUAGE.md §4)
and binds to that one name: `ref chest?` is `(ref chest)?`, and a list of both kinds of instances
is `[ref step | ref reward]`. `[Prop | Entity]` is a list of a union; `A | B?` is `A | (B?)`. `T??` (lexed as the `??`
token) is two `?`s, the same as `T?`.

## Markup

```
element   = "<" tagname (attr | spread)* ("/>" | ">" child* "<" "/" tagname ">")
attr      = attrname ("=" (string | "{" expr "}"))?    // no value = a flag (true)
spread    = "{" ".." word "}"                           // forwards the component's `..word`
attrname  = word (":" word)? ("." word)*                // on:use, palette.roof
child     = element | string | "{" expr "}" | tmpl_for | tmpl_if | tmpl_pick
tmpl_for  = "{%" "for" word (":" type)? "in" expr "%}" child* "{%" "endfor" "%}"
tmpl_if   = "{%" "if" expr "%}" child*
            ("{%" "elif" expr "%}" child*)*
            ("{%" "else" "%}" child*)?
            "{%" "endif" "%}"
tmpl_pick = "{%" "pick" weight? "%}" child*
            ("{%" "or" weight? "%}" child*)*
            "{%" "endpick" "%}"
weight    = "weight" int                                // a positive int literal, default 1
```

**Styled text** is an element too: `<text>"Hi, "<gold>{name}</gold></text>`, parsed like any
element (as an expression after `<`, as an attribute value in braces, or as a child). The
parser gives `text` and the style tags inside it no special meaning; the checker does
(CHECKER.md, "Styled text"). String literals have no markup of their own: `"a <b> c"` is
those six characters. `{% if %}`, `{% for %}` and `{% pick %}` inside a `<text>` parse like
anywhere in markup.

`{% pick %}` keeps one branch, chosen at compile time by weight (user decision 2026-11-29; it
replaced a `<pick>` element). A `<pick>` tag is a parse error whose note shows the block form.
A weight is an integer literal from 1 to 1 000 000; anything else is an error and counts as 1.
Like `{% for %}`, a `{% pick %}` can't be a markup root.

`..rest` and `{..rest}` (user decision 2026-11-29, LANGUAGE.md §5): a component's params may
end with `..name` (no type, no default; a trailing comma is fine). Anywhere else (`fn`, `on`,
`native`) it is an error, as is a param after it, a type (`..rest: Room`) or a second one.
`{..name}` may appear anywhere among an element's attributes, any number of times (a component
may spread its rest onto any number of elements); `{..name}` among the children is an error saying it goes in
the tag. Everything else about forwarding (what `rest` carries, where it may be spread) is the
checker's (CHECKER.md, "Forwarding").

A colon in a tag name is only ever a Minecraft registry prefix (`<item:armor_stand/>`,
`<block:chest/>`, `<entity:armor_stand/>`), spaces or not, followed by one word. Any other
prefix (`<lamp:wayshrine/>`) is an error whose note says import aliases use a dot
(`<lamp.wayshrine/>`); the parser then reads it as the dotted name. The closing tag must repeat
the full name as written. In attribute names, `on:` (event bindings) is the only colon.

## Statements

```
block     = "{" stmt* "}"
stmt      = "let" word (":" type)? "=" expr ";"
          | expr ("=" | "+=" | "-=") expr ";"           // any expr as target, for now
          | "if" expr block ("else" "if" expr block)* ("else" block)?
          | "for" word (":" type)? "in" expr block
          | "while" expr block
          | "return" expr? ";"
          | "wait" "until" expr ";"                      // from LANGUAGE.md §10
          | "wait" expr ";"
          | "fork" expr ";"                              // must be a call
          | "parallel" block | "cutscene" block
          | "emit" word args? ";"
          | speaker ":" expr ";"                         // a dialogue line
          | "choose" "{" option,* "}"
          | expr ";"
          | ";"                                          // empty, ignored
speaker   = word | #id | string
option    = (string | element) ("if" expr)? "=>" (block | simple_stmt)   // element: `<text>...</text>`
```

`simple_stmt` is any statement with its trailing `;` optional (`"B" => party.say("b"),`).
`parallel`, `cutscene` and `choose` are always keywords and must be followed by `{`.

## Expressions

```
expr      = choice
primary   = int | real | duration | size | string | raw | #id
          | "true" | "false" | "none"
          | word
          | "(" expr ")"
          | "[" expr,* "]"
          | "if" expr "{" expr "}" "else" ("{" expr "}" | if_expr)   // else is required
          | element                                     // <murk_shade count={2}/>
postfix   = primary ("." word | args | "?")*               // `x?`: see "Optional values"
args      = "(" (expr | word ":" expr),* ")"            // positional first, then named
unary     = ("!" | "-") unary | postfix
```

Binary operators, loosest first:

| Level | Operators | Associativity |
|---|---|---|
| 1 | `\|` random choice | n-ary: `a \| b \| c` is one `Choice` of three |
| 2 | `..` `..=` | none (`a..b..c` is an error) |
| 3 | `\|\|` | left |
| 4 | `&&` | left |
| 5 | `==` `!=` `<` `<=` `>` `>=`, `x is T` | none (`a < b < c` is an error) |
| 6 | `??` fallback | right: `a ?? b ?? c` is `a ?? (b ?? c)` |
| 7 | `+` `-` | left |
| 8 | `*` `/` `%` | left |
| 9 | `~` random range | none |
| 10 | prefix `!` `-` | |
| 11 | postfix `.name`, `(args)`, `?` | |

So `0..2~4` is `0..(2~4)`, `2 * 3~5` is `2 * (3~5)`, `(8~15) * 1s` needs its parentheses,
`-3~5` is `(-3)~5`, and `"oak" | "birch"` or `0..2 | 3..5` take the whole expression.

`<` at the start of an operand begins an element; after an operand it is less-than.

`x is T` (T a type: a record type, a component or an element kind; `ref T` for an element in the
world) tests what an element is; it sits with the comparisons, so `s is ref step && s.ready` is
`(&& (is s ref step) (. s ready))`, and like them it doesn't chain (`s is step == true` is an
error).

**Optional values** (user decision 2026-11-29, LANGUAGE.md §3). `x?` is a postfix operator as
tight as `.` and calls: `by?.effect("slowness")` is `(call (. (? by) effect) ...)`,
`heal(by?, 4)` is `(call heal (? by) 4)`, `a.b?.c` is `(. (? (. a b)) c)`. The parser accepts
it after any postfix expression; the checker allows it only as the receiver of `.` or as a
call argument (CHECKER.md, "Optional values"). `??` sits between comparisons and `+`, as in
Swift and Kotlin: `x ?? 0 + 1` is `x ?? (0 + 1)`, `x ?? 0 > 3` is `(x ?? 0) > 3`, and `ok && x
?? true` is `ok && (x ?? true)`. (C#'s `??`, below `||`, would make `x ?? 0 > 3` mean `x ?? (0 >
3)`, a type error; this reading is the useful one.) `??` is one token even without spaces
(`x??0`); `?` was only used in types before, so nothing else changed.

## Error recovery

One run reports independent errors. Each list recovers on its own: a broken statement skips to
its `;`; a missing `;` at the end of a line is reported and parsing goes on as if it were there;
a broken member skips to the next member (`state x:`, `fn f(`, `pub fn`, `on e {`, `bubble e;`, a policy word before `fn`/`on`);
a broken declaration skips to the next declaration (`component name`, `style name`, `import "`,
...), even inside unbalanced braces, so a missing `}` doesn't hide the rest of the file. A
missing `}` is reported where the next member or declaration starts. In markup, bad attributes
skip to the tag's end, unquoted text is one error per run of words, mismatched closing tags and
the wrong `{% endif %}`/`{% endfor %}`/`{% endpick %}` are reported and still close the element
or block.

## Choices where the design was ambiguous

1. **No colons in expression names** (user decision 2026-11-29, LANGUAGE.md §7). `word :` in
   an argument list is always a named argument and at the start of a statement always a
   dialogue line, whatever the spacing (`f(from:here)` is `from = here`). Import aliases use a
   dot, so `lamp.hollowmere` in an expression is an ordinary member access on the name `lamp`;
   the checker decides what the first segment is. The old form `lamp:hollowmere` elsewhere in
   an expression (no spaces) is an error saying to write `lamp.hollowmere`, and parses as that.
   Whitespace is used only for that diagnostic.
2. **Where `..` sits.** LANGUAGE.md fixes `~` (tighter than `*`) and `|` (loosest), but not
   `..`. I followed Rust: below `||`, above `|`. Ranges, comparisons and `~` don't chain.
3. **Unary minus vs `~`.** Prefix operators bind tighter than `~`: `-3~5` is `(-3)~5`, and
   `-width / 2` is `(-width) / 2`.
4. **The Rust `{` rule.** No expression starts with `{` (there are no block expressions or
   struct literals), so `if c {`, `for x in e {` and `while e {` are unambiguous automatically.
   This needs revisiting only if `{` ever starts an expression.
5. **Dialogue lines** accept any expression after `speaker:`, not only a string literal (so
   variables and interpolated strings work). The speaker is a bare word, `#id`, or a string;
   `#a.b: "x"` (a member as speaker) isn't supported.
6. **`choose` bodies** are a block or one statement whose `;` is optional; options are
   separated by `,` (trailing allowed). The option text is a string literal or a `<text>`
   element (styled text; another element there is an error at the parser).
7. **Markup roots.** A component or test has at most one root: an element or `{% if %}` (a
   `{% for %}` or `{% pick %}` root is an error). It must come right after `{`, before any member. Whether the
   `{% if %}` holds exactly one element is left to the checker.
8. **`if` as a value** must have an `else` (each branch holds one expression).
9. **`wait until cond;`** comes from LANGUAGE.md §10; the examples don't use it.
10. **Escapes**: LANGUAGE.md lists `\{ \" \\`; I also accept `\}` for symmetry (an unescaped
    `}` in a string is already literal). `\n` was added with verbatim strings,
    since a string can no longer hold a raw line break.
11. **Empty statements**: a stray `;` in a block is ignored; a `;` after a top-level
    declaration is an error.
12. **Durations** may have a decimal part (`1.5s`); units are only `s` and `t`.
13. **Old member-form `test`** (inside a component) gets a targeted error saying tests are
    top-level now.
14. **Assignment targets** and **`fork` operands** are any expression syntactically; `fork`
    reports a non-call, assignment target checks are left to the checker.

No example or LANGUAGE.md typos were fixed.

## Notes for the type checker

(The checker exists now: `src/check/`, described in `docs/CHECKER.md`, which also lists the
language questions it raised.)

Every expression, type, element, attribute, statement, param and declaration has a `NodeId`,
dense per file (`0..File::node_count`), so the checker can store types in side tables. Places
where the grammar leaves work for type-directed resolution, or makes it awkward:

- **Tag names** are `TagName`s: an optional `registry` (`item`/`block`/`entity`, then `path`
  is one word, the vanilla id) and a dotted `path`. Without a registry, `<chest/>` may be a
  component, a vanilla block/item/entity or a native primitive, decided by the slot's expected
  type. A dotted tag (`<lamp.wayshrine/>`) keeps its segments; the first is normally an import
  alias. The checker resolves the first segment (LANGUAGE.md §7: alias, property namespace,
  member, enum) and reports a name that could mean two of them.
- **Dotted names in expressions and types** aren't special either: `lamp.hollowmere` is
  `Member(Name(lamp), hollowmere)`, a style's `extends` and a named type are `DottedName`s.
  The same "first segment decides" rule applies.
- **String literals that adapt to the expected type** (enum, block id, sound...) are ordinary
  `StrLit`s and may contain `{...}` interpolation; the checker must reject interpolation where
  a registry id or enum is expected.
- **`Ending.bell`** parses as a member access on a name, the same shape as `boss.health` or
  `shrine.lamp`; the checker decides enum variant vs field.
- **Names in several namespaces**: in `component mira() { <villager ref="mira" .../> ...
  mira: "..." }` the word `mira` is both a component and a ref. The checker needs a lookup
  order (locals/params, then refs and state, then declarations, probably).
- **Handler bindings** (`on:use={try_light}`) are just `Name` expressions; binding by signature
  happens in the checker. `on:defeated={office.unlock_doors}` is a member expression used as a
  function value.
- **Named arguments** can only be matched once the callee's signature is known
  (`party.title(..., subtitle: ...)`, `sim.entities(name: ...)`), and some callees are
  standard-library builtins.
- **`emit name(args)`**: the event name is an identifier, not an expression; its argument types
  come from the matching `on name(params)` handlers, which may be in other components.
- **`|` means two things**: a union in types, a random choice in expressions. The grammars are
  separate, so there's no parse ambiguity, but a value like `"oak" | "birch"` must check
  each alternative against the expected type.
- **`none`** has no type of its own; it needs an expected `T?`.
- **Sizes** are literal-only (`7x7`): a computed size (`w x d`) has no syntax. A language
  question if generated components need it.
- **Text children**: `"..."` children are `Node::Text`; whether they're allowed depends on the
  component's `children: text` param.
