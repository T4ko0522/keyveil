# P03　入力透過とフォーカスの検証

`cargo test -p keyveil-overlay --test state` で手動折りたたみ、フォーカス前後の Esc を確認した。Rune ビューは入力対象を操作ボタンと秘密入力に限定し、focus-within と Esc を接続した。

この検証は compositor から背面アプリへのイベント転送を観測していない。実機では別アプリで入力を続けながら確認する。
