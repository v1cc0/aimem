# aimem-core

**Language / 语言 / 言語:** [English](https://github.com/v1cc0/aimem/blob/v26.1231-1/crates/aimem-core/README.md) | [简体中文](https://github.com/v1cc0/aimem/blob/v26.1231-1/crates/aimem-core/README.zh-CN.md) | 日本語

`aimem-core` は AiMem の Rust コアライブラリです。

- Turso に記録を保存し、WAL で複数プロセスからのアクセスを調整します。
- プロジェクトのファイルや会話を取り込み、キーワード検索とベクトル検索を組み合わせます。キーワードによる代替検索は日本語と中国語に対応します。
- 記憶の階層、知識グラフ、マルチモーダル型 `ContentPart` を提供します。
- 埋め込みのプロバイダー、モデル、次元を確認し、互換性のないベクトルの混在を防ぎます。

## バージョン 0.6.0

Wing や Room で絞り込んだ検索でも、全文検索のスコアに基づく順位が保たれます。AiMem は引き続き Turso `0.9.0-pre.10` を使います。アプリケーションが Turso にも直接依存する場合は、同じバージョンを指定してください。CLI と MCP サーバーは `aimem-cli` に含まれます。[0.6.0 リリースノート](https://github.com/v1cc0/aimem/releases/tag/v0.6.0)

### MiniLM からの移行

EmbeddingGemma 2 ONNX Q8 は 768 次元のベクトルを使用します。MiniLM のデータベースを移行する場合は、書き込みを停止してデータベースと WAL の付随ファイルをバックアップします。元のテキストを別のデータベースに取り込んでから、新しいベクトルを生成してください。各データベースで使う埋め込みのプロバイダー、モデル、次元は統一します。

`EmbedError::Fastembed` にマッチするコードは `EmbedError::Local` に切り替えてください。検索用のベクトルを直接生成するときは `embed_query` を使用します。[0.5.0 の移行手順](https://github.com/v1cc0/aimem/blob/v0.5.0/CHANGELOG.md)

## インストール

Rust 1.95 以降が必要です。サンプルでは Tokio と Anyhow も使用します。

以下の手順で Plain 版を追加します。埋め込みの例を実行するには `cargo add aimem-core@26.1231.1 --features rag` も実行してください。

```bash
cargo add aimem-core@26.1231.1 anyhow
cargo add tokio --features macros,rt-multi-thread
```

既定の crate ビルドは Plain で、ONNX と Gemini のモデル依存関係を含みません。`LocalEmbedder` または `Gemini2Embedder` を使うには `aimem-core` の `rag` feature を有効にしてください。

## API のインポート

```rust
use aimem_core::prelude::*;
```

## 埋め込みモデル

### ローカルモデル

`LocalEmbedder` は ONNX Runtime で Q8 テキストモデルを実行し、正規化した 768 次元ベクトルを生成します。初回は約 314 MB のモデルの重みとトークナイザーを取得します。`HF_HOME` または `HF_HUB_CACHE` でキャッシュの場所を指定できます。取得後はオフラインで実行できます。[EmbeddingGemma 2 ONNX](https://huggingface.co/onnx-community/embeddinggemma-2-ONNX)

マルチモーダル入力では、テキスト部分を最大 8,192 トークンまで処理します。`embed` と `embed_one` は文書用の接頭辞を、`embed_query` は検索用の接頭辞を追加します。`Searcher` は検索用の API を自動で使います。

### リモートモデル

`Gemini2Embedder` を選択すると、明示的に渡したテキスト、データ URI、バイト列を送信します。ローカルファイルの URI だけを渡しても、そのファイルはアップロードされません。

## データベースの互換性

`aimem-core` は、ベクトルの書き込みと意味検索の際に、プロバイダー、モデル、次元を確認します。MiniLM、ローカルの EmbeddingGemma 2、リモートの Gemini には、それぞれ別のデータベースを使います。モデルを変更する場合は、元のテキストを再び取り込んでベクトルを生成してください。

## 記録の作成と保存

```rust,no_run
use aimem_core::prelude::*;

let drawer = Drawer::new("id", "wing", "room", "content", "agent")
    .with_source_file("README.md");
```

`MemoryStack` で固定 ID を使って記録を保存します。

```rust,no_run
use std::sync::Arc;
use aimem_core::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let db = AimemDb::open(&cfg.db_path).await?;
    let embedder = Arc::new(LocalEmbedder::new()?);
    let stack = MemoryStack::new(db, embedder, &cfg);

    let inserted = stack
        .file_drawer_with_id(
            "attachment.chunk.001",
            "attachments",
            "user-123",
            "Attachment chunk body".to_string(),
            vec![ContentPart::text("Attachment chunk body")],
            Some("report.pdf"),
            1,
            "example",
        )
        .await?;

    println!("inserted={inserted}");
    Ok(())
}
```

固定 ID が付いた関連レコードを一括で保存できます。たとえば、同じ添付ファイルの要約と本文の断片をまとめて保存できます。

```rust,no_run
use std::sync::Arc;
use aimem_core::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let db = AimemDb::open(&cfg.db_path).await?;
    let embedder = Arc::new(LocalEmbedder::new()?);
    let stack = MemoryStack::new(db, embedder, &cfg);

    let inserted = stack
        .file_drawers_with_ids(&[
            DrawerFilingRequest::new(
                "attachment.summary.001",
                "attachments",
                "user-123",
                "Attachment summary".to_string(),
                "example",
            )
            .with_parts(vec![ContentPart::text("Attachment summary")])
            .with_source_file("report.pdf"),
            DrawerFilingRequest::new(
                "attachment.chunk.001",
                "attachments",
                "user-123",
                "Attachment chunk 1".to_string(),
                "example",
            )
            .with_parts(vec![ContentPart::text("Attachment chunk 1")])
            .with_source_file("report.pdf")
            .with_chunk_index(1),
        ])
        .await?;

    println!("inserted={inserted:?}");
    Ok(())
}
```

AiMem は埋め込みを生成する前に ID を確認します。同じバッチを再試行した場合、埋め込みの生成は未保存の記録だけに行います。

## ハイブリッド検索

`Searcher::hybrid_search(...)` は Turso の全文検索とベクトル検索の順位を RRF（相互順位融合）で組み合わせます。

## テキストを直接保存する

```rust,no_run
use std::sync::Arc;
use aimem_core::prelude::*;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let db = AimemDb::open(&cfg.db_path).await?;
    let embedder = Arc::new(LocalEmbedder::new()?);
    let stack = MemoryStack::new(db, embedder, &cfg);
    let id = stack.file_text("demo", "notes", "remember this", "example").await?;
    println!("{id}");
    Ok(())
}
```
