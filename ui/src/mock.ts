// Browser-only mode for UI work: serves data from `purr --json > ui/public/mock.json`.
import { mockIPC } from "@tauri-apps/api/mocks";

export async function install() {
  const res = await fetch("/mock.json");
  if (!res.ok) throw new Error("Not running in Tauri and no ui/public/mock.json; run `purr <branch> --json > ui/public/mock.json`");
  const data = await res.json();
  mockIPC((cmd, args: any) => {
    if (cmd === "get_session") return data.session;
    if (cmd === "get_file_diff") return data.diffs.find((d: any) => d.path === args.path);
    if (cmd === "refresh") return null;
    if (cmd === "open_in_editor") return `(mock) would open ${args.path}:${args.line}`;
    if (cmd === "explain")
      return new Promise((r) =>
        setTimeout(
          () =>
            r(
              `Create class \`Thing\` that inherits \`Base\` (mock answer for lines ${args.start}–${args.end})\n   Has field \`name\`: text, required\n   Has field \`score\`: decimal number or none\n      \`Field(...)\` adds rules: when given, it must be between 0.0 and 1.0\nReplaces: \`score\` was always 1`,
            ),
          300,
        ),
      );
  });
}
