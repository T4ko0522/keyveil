# ショートカット操作後のキーボードフォーカス

## 状態

決定。通常表示とホバーでは背面の入力を維持し、明示した `keyveil focus` に限り排他的な入力を要求する。

## 背景

[製品仕様](../../keyveil-spec.md) は on-demand とショートカットによるフォーカスを求める。[Sway 1.12 での検証](../poc/p10-secret-input/implementation.md#仮想キーボードと表示権の失効)では、表示中の AskPass に模擬 Focus と実 CLI の `keyveil focus` を別々に試し、on-demand の再指定から 850 ms 間はキーボードのフォーカスが移らず、入力欄のクリック後に移った。[Issue #27](https://github.com/T4ko0522/keyveil/issues/27)

Sway 1.12 の [クリック処理](https://github.com/swaywm/sway/blob/1.12/sway/input/seatop_default.c#L242-L245)はレイヤーにフォーカスを渡す。[xdg-activation](https://github.com/swaywm/sway/blob/1.12/sway/xdg_activation_v1.c#L11-L14) は xdg_surface が対象で、[レイヤーの再配置](https://github.com/swaywm/sway/blob/1.12/sway/desktop/layer_shell.c#L110-L136)では on-demand のフォーカス維持を保証できない。

## 選択肢と影響

- on-demand を維持する。ショートカットだけでの入力先変更は保証せず、入力前に対象欄をクリックする運用とする。
- 明示的なショートカット操作に限り、排他的な入力を検討する。背面アプリがキーを受け取れなくなるため、解除条件と異常終了時の挙動を検証する必要がある。

## 解除条件

折りたたみ、非表示、表示権の失効、終了で排他的入力を解除する。次の要求には引き継がない。隔離 Sway で通常のクリック入力、明示操作、解除を検証する。
