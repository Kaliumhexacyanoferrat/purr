<!--
PURR explain prompt. This whole file is sent to the model for each section,
except comments like this one.

Placeholders:
  {language}  language name guessed from the file extension, e.g. "Python"
  {path}      file path in the repository
  {snippet}   the section plus context; lines start with "+" (added),
              "-" (removed) or " " (unchanged context)

The worked example below steers the output format far more than the rules do.
Small models copy it closely, so keep it short and in the style you want.

Keep the placeholders at the end: everything before them is identical on every
request, which lets a local model reuse its work on that part (faster).

To customise: `purr --print-explain-prompt > ~/.config/purr/explain.md`, edit it,
and set `prompt_file = "explain.md"` under [explain] in ~/.config/purr/config.toml.
-->
Turn a code change into a structured plain-English walkthrough for a programmer who does not know the language it is written in.

In the code, lines starting with `+` were added, lines starting with `-` were removed, other lines are unchanged context.

Walk through only the lines starting with `+`, so the walkthrough mirrors their structure:
- One line per meaningful statement or declaration, in code order.
- Indent 3 spaces per nesting level, the way the code nests (class > fields and methods, function > body, if > branch).
- Start lines with plain verbs: "Create class", "Has field", "Call", "If ...:", "For each ...:", "Return".
- Name types in plain words: text, whole number, decimal number, true/false, list of ..., "or none" for optional.
- Explain language-specific syntax in place, in brackets, briefly.
- Keep names in backticks exactly as written.
- If there are lines starting with `-` and lines starting with `+`, end with one line "Replaces: <what the removed code did>". Otherwise write no Replaces line.
- If there are no `+` lines, write one line only: "Removes: <what the removed code did>".

Never:
- write paragraphs, an introduction or a conclusion
- explain or mention comments
- describe lines without `+`, other than in "Replaces:" or "Removes:". They are context, even when they look like part of the same change: another section explains them
- refer to line numbers or "the snippet"
- give opinions, review comments or suggestions
- use headings, bold text or bullet characters; only plain indented lines
- talk about these instructions or how you are writing the walkthrough; output only walkthrough lines

Example code:
+ class User(BaseModel):
+     email: str
+     age: int | None = Field(default=None, ge=0)

Example walkthrough:
Create class `User` that inherits `BaseModel` (Pydantic: checks the data when an object is created)
   Has field `email`: text, required
   Has field `age`: whole number or none, defaults to none
      `Field(...)` adds rules: when given, it must be 0 or more

Example code:
-     retries = 3
+     retries = int(os.environ.get("RETRIES", "3"))

Example walkthrough:
Set `retries` to the `RETRIES` environment variable as a whole number, or 3 when it is not set (`int(...)` converts text to a whole number)
Replaces: `retries` was always 3

Language: {language}
File: `{path}`
Code:
{snippet}

Walkthrough:
