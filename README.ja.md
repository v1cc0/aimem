# AiMem

[English](README.md) | [简体中文](README.zh-CN.md) | **日本語**

[![crates.io: aimem-core](https://img.shields.io/crates/v/aimem-core)](https://crates.io/crates/aimem-core)
[![crates.io: aimem-cli](https://img.shields.io/crates/v/aimem-cli)](https://crates.io/crates/aimem-cli)

AiMem は、AI エージェント向けの検索可能なローカルメモリです。プロジェクトのメモ、会話、知識グラフを Turso データベースに保存します。`aimem` はコマンドラインや MCP サーバーとして使えます。Rust アプリケーションには `aimem-core` ライブラリを組み込めます。

## インストール

[26.1231-1 のリリースページ](https://github.com/v1cc0/aimem/releases/tag/v26.1231-1)から Linux 向けの Plain 版アーカイブをダウンロードします。**x86_64 GNU** 版で必要な glibc のバージョンはリリースノートを参照してください。**aarch64 musl** 版は静的リンクされています。アーカイブを展開し、`aimem` を `PATH` に含まれるディレクトリに置いてください。

Rust 1.95 以降を使って、モデル依存関係のない既定の Plain 版 CLI を crates.io からインストールすることもできます。

```bash
cargo install aimem-cli --version 26.1231.1 --locked
```

ローカル ONNX と Gemini を使うには、`rag` feature を有効にしてインストールします。

```bash
cargo install aimem-cli --version 26.1231.1 --locked --features rag
```

ソースから Plain 版をインストールするには、リポジトリのルートで `cargo install --locked --path crates/aimem-cli` を実行してください。

### Pi 拡張機能（`pi-aimem`）

npm パッケージに含まれるのは Pi 拡張機能だけです。`aimem` CLI は別途インストールしてください。Git と Pi が必要です（Pi 1.12.0 で動作確認済み。このバージョンには Node.js 22.19.0 以降が必要です）。

**インストール・更新前にお読みください：** Pi プロファイルで無効にしていない限り、拡張機能を読み込むと AiMem が自動で動作します。Pi は、検証済みの短いプロジェクトの知見を個別の確認なしでローカル DB に保存できます。AiMem は既定で、以降の Git コミットを上限付きのメッセージ、パス、テキスト差分とともに保存します。現在のコミットを基準とし、それ以前の履歴は取り込みません。Pi はプロジェクトの記憶を検索し、現在のセッションのブランチから限定されたテキストやツールの記録を参照できます。取得した抜粋は選択したモデルの提供元に送信されることがあります。認証情報、非公開コード、個人情報がフィルターを通過する可能性があります。この保存や送信を許容できない場合は、そのプロファイルで拡張機能を読み込まないでください。過去のセッションの自動取り込みやコマンドの再実行は行いません。 Jev の追加チェックは既定で無効です。有効にすると、ローカルチェックを通過した短い知見カードの候補が、保存前に設定済みの分類エンドポイントに送信されます。

オプションの[プロジェクトのセッション履歴](docs/coding-agent-memory.md#portable-session-history)は既定で無効です。有効にすると、フィルターを通過したユーザーとアシスタントのテキストをローカルの Codes DB に保存し、閲覧やエクスポートができます。完全なセッションバックアップではありません。

1. 先に上記の Plain 版 CLI をインストールし、`aimem --help` に `--codes` と `session` があることを確認してください。
2. **Pi 拡張機能をインストールします。** 次のどちらか一方だけを使ってください。以前に `~/.pi/agent/extensions/aimem-memory.ts` にシンボリックリンクを作成していた場合は、先に削除してください。
   - **npm からインストール（推奨）：** `pi install npm:pi-aimem`
   - **ソースからインストールする場合は、チェックアウトのルートで：** `pi install .`

   Git リポジトリ内で Pi を再起動し、`/aimem status` で動作を確認します。
   `/aimem off` で現在の Pi の AiMem 支援とローカル DB へのアクセスを停止し、`/aimem on` で再開します。停止してもデータは削除されず、モデルに送信済みの内容は取り消せません。[Pi コマンドと Git アーカイブの設定](docs/coding-agent-memory.md#pi-slash-commands-no-model-required)。

   **新しいデータベースは空の場合もあります。** 再利用できる知見があるときだけ保存します。Git の基準コミットを設定しても記録は追加されません。Git アーカイブは現在の基準から始まり、過去のコミットをさかのぼって記録しません。

## クイックスタート

取り込むプロジェクトのルートに、次の内容で `aimem.yaml` を保存します。たとえば Turso を採用した理由を書いたメモなど、取り込み対象のテキストをプロジェクトに置いてください。

```yaml
wing: demo_app
rooms:
  - name: backend
    description: Backend code and design decisions
    keywords: [router, database, turso]
```

プロジェクトを取り込んで検索します。`--no-embed` を付けると、取り込み時にモデルをダウンロードせず、テキストの索引だけを作成します。

```bash
aimem mine /path/to/project --no-embed
aimem status
aimem search "Turso"
aimem wake-up
```

`aimem status` はデータベースのパス、記録数、埋め込みの設定を表示します。`aimem wake-up` はアイデンティティ情報と記憶の要約を表示します。会話のエクスポートを取り込むには `aimem mine /path/to/exports --mode convos --no-embed` を使います。

## MCP

**MCP の互換性について：0.5.5 以降、`aimem --mcp` の既定は plain モードです。それ以前のバージョンから更新する際にキーワード検索とローカルのベクトル検索を引き続き組み合わせるには、`aimem --mcp --rag` を実行してください。**

plain モードを明示するには、`aimem --mcp --plain` を実行します。`mcpServers` 形式のクライアントでは、次の設定で標準入出力を使う MCP サーバーが既定の plain モードで起動します。

```json
{
  "mcpServers": {
    "aimem": {
      "command": "aimem",
      "args": ["--mcp"]
    }
  }
}
```

plain モードを明示するには `"args"` を `["--mcp", "--plain"]` に、RAG モードに切り替えるには `["--mcp", "--rag"]` に設定します。

plain モードではキーワード検索を行い、重複の判定にはテキストの完全一致だけを使います。埋め込みモデルのダウンロードや読み込み、推論は行わず、新しいベクトルも生成しません。どちらのモードもメモリパレスに同じローカルデータベースを使い、既存のベクトルはそのまま残ります。RAG モードの初回利用時には、ローカルモデルがダウンロードされることがあります。plain モードで追加した記録も RAG モードでキーワード検索できますが、切り替えてもそれらのベクトルは自動生成されません。既定のビルドでは、単独で実行する `aimem mine` と `aimem search` は Plain モードです。Cargo の `rag` feature でローカル ONNX と Gemini の依存関係が有効になります。MCP バイナリも既定は Plain で、RAG には `--mcp --rag` が必要です。

従来の `aimem-mcp` を起動しているクライアントでは、コマンドを `aimem` に変更し、引数は上記のいずれかを使ってください。これまでのデータベースのパスをそのまま使えます。パスを明示する場合は、引数配列に `"--db-path", "/path/to/aimem.db"` を追加するか、`AIMEM_DB_PATH` を設定します。

### ツール

- `aimem_status`, `aimem_list_wings`, `aimem_list_rooms`, `aimem_get_taxonomy`, `aimem_get_aaak_spec`
- `aimem_search`, `aimem_check_duplicate`, `aimem_add_drawer`, `aimem_delete_drawer`
- `code_record_repo`, `code_record_experience`, `code_record_command`, `code_record_round_summary`, `code_search_experience`, `code_context`, `code_delete_experience`

`code_*` ツールでは、明示的に渡したリポジトリのメモ、テスト結果、開発で得た知見を保存して検索できます。知見の検索は、どちらの MCP モードでもキーワードのみを使います。`code_record_repo` は指定したリポジトリの既知のマニフェストや Git メタデータを確認できます。[MCP の動作確認手順](docs/private-code-mcp-smoke-test.md)

## 検索と埋め込み

- **埋め込みを有効にした場合のローカル処理。** ローカルの意味検索では [EmbeddingGemma 2 ONNX Q8](https://huggingface.co/onnx-community/embeddinggemma-2-ONNX) が正規化した 768 次元ベクトルを生成します。初回は約 314 MB のモデルの重みとトークナイザーを取得し、以後はキャッシュでオフライン実行できます。ローカルモデルはテキストを最大 8,192 トークンまで処理します。
- **キーワード検索。** テキストだけを保存した記録も検索できます。埋め込みモデルが使える場合、CLI の検索と RAG モードの MCP 検索では、キーワード検索とベクトル検索の結果を組み合わせます。キーワードによる代替検索は日本語と中国語に対応します。
- **任意でリモート処理。** `aimem mine` と `aimem search` では、`GEMINI_API_KEY` を設定するか `--gemini-key` を渡すと Gemini を使えます。Rust API からは明示的に渡したテキスト、データ URI、バイト列を送信できます。ファイルの URI だけを渡してもファイルはアップロードされません。

## 設定

| 設定項目 | 既定値または用途 |
| --- | --- |
| `AIMEM_DB_PATH` | データベースのパス。既定は `~/.aimem/aimem.db` です。Turso が同じディレクトリに `.db-wal` と `.db-tshm` を作成することがあります。 |
| `AIMEM_IDENTITY_PATH` | アイデンティティ情報のファイル。既定は `~/.aimem/identity.txt` です。 |
| `GEMINI_API_KEY` | CLI での取り込みと検索にリモート埋め込みを使うためのキーです。 |
| `HF_HOME`、`HF_HUB_CACHE` | Hugging Face のモデルキャッシュの場所を指定します。 |

## 0.6.0 への更新

- 0.5.5 からの更新にデータベーススキーマの移行は不要です。Wing や Room で絞り込んだ検索でも、全文検索のスコアに基づく順位が保たれます。[0.6.0 リリースノート](https://github.com/v1cc0/aimem/releases/tag/v0.6.0)
- AiMem では、全文検索のビルド修正を含む Turso `0.9.0-pre.10` を使用しています。Rust アプリケーションでも Turso に直接依存する場合は、バージョンをそろえてください。
- MiniLM を使用していたバージョンから更新する場合は、書き込みを停止し、データベースと WAL の付随ファイルをバックアップしてください。元のテキストを別のデータベースに取り込み、EmbeddingGemma 2 のベクトルを生成します。データベースごとに埋め込みのプロバイダー、モデル、次元を統一してください。[0.5.0 の移行手順](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)

## Rust ライブラリ

```bash
cargo add aimem-core@26.1231.1 anyhow
cargo add tokio --features macros,rt-multi-thread
```

```rust
use aimem_core::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let db = AimemDb::open("./aimem.db").await?;
    let drawer = Drawer::new(
        "drawer_demo_001",
        "demo_app",
        "backend",
        "We chose Turso so storage and retrieval stay local.",
        "example",
    );

    db.insert_drawer(&drawer, None).await?;
    let hits = Searcher::keyword_only(db)
        .keyword_search("Turso", Some("demo_app"), None, 5)
        .await?;
    println!("hits = {}", hits.len());
    Ok(())
}
```

ライブラリはハイブリッド検索と知識グラフに対応し、`MemoryStack::file_drawers_with_ids` で関連する記録をまとめて保存できます。[ライブラリガイド](crates/aimem-core/README.ja.md) · [CLI ガイド](crates/aimem-cli/README.ja.md) · [ベンチマーク](benchmarks/BENCHMARKS.md)

## ライセンス

MIT。[MemPalace](https://github.com/milla-jovovich/mempalace) に着想を得ています。Issue は歓迎します。AI が生成したプルリクエストには対応しない場合があります。
