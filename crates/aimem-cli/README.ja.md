# aimem-cli

[English](https://github.com/v1cc0/aimem/blob/v26.1231-1/crates/aimem-cli/README.md) | [简体中文](https://github.com/v1cc0/aimem/blob/v26.1231-1/crates/aimem-cli/README.zh-CN.md) | **日本語**

`aimem` は、AiMem のローカルメモリを使うコマンドラインツールで、標準入出力で通信する MCP サーバーとしても動作します。

## インストール

Rust 1.95 以降を使って、既定の Plain 版を crates.io からインストールします。

```bash
cargo install aimem-cli --version 26.1231.1 --locked
```

ローカル ONNX と Gemini を使うには、`rag` feature を有効にしてインストールします。

```bash
cargo install aimem-cli --version 26.1231.1 --locked --features rag
```

ソースから Plain 版をインストールするには、リポジトリのルートで `cargo install --locked --path crates/aimem-cli` を実行してください。

## コマンドラインで使う

取り込むプロジェクトのルートに `aimem.yaml` を作成し、`wing` の名前を指定します。`--no-embed` を付けると、テキストだけを取り込めます。[プロジェクト設定の例](https://github.com/v1cc0/aimem/blob/v26.1231-1/README.ja.md#クイックスタート)

```bash
aimem mine /path/to/project --no-embed
aimem mine /path/to/exports --mode convos --no-embed
aimem status
aimem search "Turso"
aimem wake-up
```

既定のビルドでは、単独で実行する `aimem mine` と `aimem search` は Plain モードです。`rag` feature を有効にするとローカル ONNX と Gemini の埋め込み依存関係が加わります。MCP サーバーも既定は Plain で、RAG を使うには `--mcp --rag` を指定します。

## MCP クライアントを接続する

**MCP の互換性について：0.5.5 以降、`aimem --mcp` の既定は plain モードです。それ以前のバージョンから更新する際にキーワード検索とローカルのベクトル検索を引き続き組み合わせるには、`aimem --mcp --rag` を実行してください。**

plain モードを明示するには、`aimem --mcp --plain` を実行します。次のようにクライアントを設定すると、標準入出力を使うサーバーが既定の plain モードで起動します。従来の `aimem-mcp` を起動しているクライアントでは、例に合わせてコマンドを `aimem` に変更してください。

```json
{
  "command": "aimem",
  "args": ["--mcp"]
}
```

plain モードを明示するには `"args"` を `["--mcp", "--plain"]` に、RAG モードに切り替えるには `["--mcp", "--rag"]` に設定します。

plain モードではキーワード検索を行い、重複の判定にはテキストの完全一致だけを使います。埋め込みモデルのダウンロードや読み込み、推論は行わず、新しいベクトルも生成しません。どちらのモードもメモリパレスに同じローカルデータベースを使い、既存のベクトルはそのまま残ります。RAG モードの初回利用時には、ローカルモデルがダウンロードされることがあります。plain モードで追加した記録も RAG モードでキーワード検索できますが、切り替えてもそれらのベクトルは自動生成されません。`aimem mine` と `aimem search` を直接実行したときの動作は変わりません。

CLI と MCP サーバーは同じデータベースを使います。既定のパスは `~/.aimem/aimem.db` です。別のファイルを使うには、`AIMEM_DB_PATH` または `--db-path /path/to/aimem.db` を指定します。[MCP ツール一覧（26.1231.1）](https://github.com/v1cc0/aimem/blob/v26.1231-1/README.ja.md#mcp)

## 更新

0.6.0 では、Wing や Room で絞り込んだ検索でも、全文検索のスコアに基づく順位が保たれます。0.5.5 からの更新にデータベーススキーマの移行は不要です。MiniLM を使っていたバージョンから更新する場合は、古いデータベースと WAL の付随ファイルをバックアップし、元のテキストを別のデータベースに取り込んで現在のモデルでベクトルを生成してください。[0.5.0 の移行手順](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)
