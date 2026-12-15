<!--
PURR explain prompt, short variant: same output format as explain.md in about a
third of the tokens, for local models (faster to read, less to get lost in).
Used when [explain] prompt = "short". Meant for small non-thinking local models:
thinking models (qwen3, deepseek-r1 and the like) tend to deliberate much longer on
it than on the detailed explain.md, so for them it is slower, not faster.
Placeholders and customisation: see explain.md. Keep the placeholders at the end.
-->
Explain the `+` lines as a plain-English outline for a programmer who does not know the language.
One line per statement, indented 3 spaces per nesting level. Plain types (text, whole number, list of ..., or none). Brief syntax notes in brackets. Names in backticks.
Lines without `+` are context: skip them. If there are `-` lines too, end with "Replaces: <what was there>". If there are no `+` lines, write only "Removes: <what is gone>".
No intro, no summary, no opinions, no markdown, never explain comments.

Example:
+ def total(items):
+     return sum(i.price for i in items)
Outline:
Create function `total` that takes `items`
   Return the sum of `price` of every item in `items` (`... for i in items` loops inline)

Language: {language}
File: `{path}`
Code:
{snippet}
Outline:
