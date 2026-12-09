# aimem-cli

[English](https://github.com/v1cc0/aimem/blob/v0.5.2/crates/aimem-cli/README.md) | [简体中文](https://github.com/v1cc0/aimem/blob/v0.5.2/crates/aimem-cli/README.zh-CN.md) | **日本語**

`aimem` は、AiMem のローカルメモリを使うコマンドラインツールで、標準入出力で通信する MCP サーバーとしても動作します。

## インストール

ビルドには Rust 1.95 以降が必要です。

```bash
cargo install aimem-cli --version 0.5.2 --locked
```

## コマンドラインで使う

取り込むプロジェクトのルートに `aimem.yaml` を作成し、`wing` の名前を指定します。`--no-embed` を付けると、テキストだけを取り込めます。[プロジェクト設定の例](https://github.com/v1cc0/aimem/blob/v0.5.2/README.ja.md#クイックスタート)

```bash
aimem mine /path/to/project --no-embed
aimem mine /path/to/exports --mode convos --no-embed
aimem status
aimem search "Turso"
aimem wake-up
```

埋め込みモデルが使える場合は、キーワード検索とベクトル検索の結果を組み合わせます。ローカルモデルの初回読み込み時に、約 314 MB の重みとトークナイザーを取得します。CLI の取り込みや検索で Gemini を使う場合は、`GEMINI_API_KEY` を設定するか、`--gemini-key` を指定してください。

## MCP クライアントを接続する

`aimem --mcp` でサーバーを起動します。従来 `aimem-mcp` を使っていたクライアントは、次のようにコマンドと引数を変更してください。

```json
{
  "command": "aimem",
  "args": ["--mcp"]
}
```

CLI と MCP サーバーは同じデータベースを使います。既定のパスは `~/.aimem/aimem.db` です。別のファイルを使うには、`AIMEM_DB_PATH` または `--db-path /path/to/aimem.db` を指定します。[MCP の設定例とツール一覧](https://github.com/v1cc0/aimem/blob/v0.5.2/README.ja.md#mcp)

## 更新

0.5.2 では MCP サーバーを `aimem` に統合し、全文検索のビルド修正を含む Turso `0.9.0-pre.9` を使用しています。MiniLM を使っていたバージョンから更新する場合は、古いデータベースと WAL の付随ファイルをバックアップし、元のテキストを別のデータベースに取り込んで現在のモデルでベクトルを生成してください。[0.5.0 の移行手順](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)
