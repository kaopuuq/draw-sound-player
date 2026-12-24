# draw-sound-player

Windows 上でお絵描き配信（YouTube / OBS Studio）を行う際、指定したペイントソフトでペンを動かしている間だけ鉛筆などの描画ループ音源を自動再生する軽量デスクトップツールです。

コマンド操作なしでダブルクリック起動・終了でき、OBS Studio の「アプリケーション音声キャプチャ」で BGM や声と分離して取り込めます。

## 主な特徴

- 起動中のアプリ一覧から対象ペイントソフトを 1 つ選択し、次回起動時に自動復元
- 仮の標準描画音源（WAV）を同梱し、任意の WAV ファイルへの差し替えと標準音源への戻しに対応
- 対象ソフトが最前面かつペン接地＋移動中のみ自動ループ再生し、描き始め・描き終わりにフェードを適用
- 音量調整（0%〜100%）・一時停止・状態とエラー表示を備えた小さな操作ウィンドウ

詳細な要件は [docs/spec.md](docs/spec.md)、技術スタックと構成は [docs/design.md](docs/design.md) を参照してください。

## 開発の進め方

Rust ツールチェーン（`stable`、`clippy`、`rustfmt`、および `x86_64-pc-windows-gnu` ターゲット）が必要です。未導入の場合は [rustup](https://rustup.rs/) から導入し、以下を実行してください。

```bash
rustup target add x86_64-pc-windows-gnu
```

クローンしたら `./scripts/setup` を実行します。変更は `./scripts/check` で確かめます。プッシュ前と CI でも同じものが動きます。

| 目的 | コマンド |
| --- | --- |
| クローン直後の準備 | `./scripts/setup` |
| 検証（フォーマット・型チェック・lint・Windows ターゲット検証・テスト） | `./scripts/check` |
| アプリの実行（Windows 環境） | `cargo run` |

### 配布用ビルド（GitHub Releases）

`v` で始まるタグ（例: `v0.1.0`）を push すると、`.github/workflows/release.yml` が Windows 向け `.exe` をビルドして ZIP にまとめ、GitHub Releases を自動作成します。GitHub Actions の画面から手動実行（`workflow_dispatch`）してアーティファクトだけ確認することもできます。

エージェントには、次のように頼めます。

| したいこと | 頼み方 |
| --- | --- |
| 新しい機能の仕様を、質問に答えながら決める | 「define-spec スキルで仕様を決めたい」 |
| 作業を中断する、別のエージェントに替える | 「handoff スキルで状態を残して」。コミットしてから替える |
| 続きから再開する | 「handoff スキルで続きから」 |
| 変更を別の目で確かめる | 新しいセッションで「review-change スキルでこの変更をレビューして」 |

仕様は `docs/spec.md`、設計は `docs/design.md`、エージェントへの指示は `AGENTS.md` にあります。
