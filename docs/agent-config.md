# エージェント設定の仕組み

どのエージェントも同じ指示とスキルを読む。指示の正本は `AGENTS.md`、スキルの正本は `.agents/skills/` にある。同じ内容をエージェントごとに書くと食い違い、替えたときに挙動が変わるため、正本は1つだけにしている。

## 正本への接続

正本を直接読めないエージェントには、内容を持たない接続だけを置いている。

| エージェント | 指示 | スキル | 確認方法(2026-12-22時点) |
| --- | --- | --- | --- |
| Codex | `AGENTS.md` | `.agents/skills/` | CLI 0.179.0で読み込みを確認 |
| Gemini CLI | `.gemini/settings.json` で `AGENTS.md` を指定 | `.agents/skills/` | スキルはCLI 0.74.1で確認。指示は公式ドキュメント |
| Claude Code | `CLAUDE.md` から `@AGENTS.md` でimport | `.claude/skills/` のシンボリックリンク | 2.1.356で読み込みを確認 |
| Cursor | `AGENTS.md` | `.agents/skills/` と `.claude/skills/` | 公式ドキュメント |
| GitHub Copilot | `AGENTS.md` | `.agents/skills/`、`.claude/skills/`、`.github/skills/` | 公式ドキュメント |

- 接続はgitで管理し、生成ツールは使わない。生成物が正本とずれる余地と、ツールへの依存を増やさないため。
- Claude Codeは2.1.277以降、`CLAUDE.md` がなければ `AGENTS.md` を直接読む。それでも `CLAUDE.md` を置くのは、古い版でも動き、`CLAUDE.local.md` を置いても `AGENTS.md` が読まれるようにするため。
- 接続が切れたり、特定のエージェントしか読まない場所に内容が書かれたりすると、`scripts/check-agent-config` が失敗する。

## 品質の関門

合否は `scripts/check` が決め、git hookとCIが同じものを実行する。エージェント固有のhookには置かない。どのエージェントで作業しても、人が手で直しても、同じように効かせるため。

## 共通化していないもの

MCPサーバーと権限の設定は、エージェントごとに形式が違い、共通の置き場所がない。必要なら各エージェントの設定ファイルに書く。

## 制約

- Windowsでシンボリックリンクを使うには、開発者モードと `git config core.symlinks true` が要る。WSLなら不要。
- CursorとCopilotは両方のスキル置き場を読むので、同じスキルが二重に表示される可能性がある(未確認)。
