# AmeKit 共通 UI コンポーネント集のお知らせ & Hirari 連携提案

`AI-SLOP-Family` 配下に、AmeUI アプリ間で共通利用できる軽量・オプトイン型 `.ame` UI コンポーネント集 **[AmeKit](../../AmeKit/README.md)** を新設しました。

## なぜ作ったか
- 検索バー・ピルスライダー・メディア再生カード・設定トグル・確認ダイアログなどを各アプリ（Kagari / Hirari / Kaze / Iroai）で毎回 `<svg>` や `Padding` で手組みすると、文字の端張り付きや横軸・縦中央ズレが起きやすいため。
- 使いたいコンポーネントのファイルだけを `import` する選択式なので、不要な部品を抱え込まずに使えます。

## 現在の収録モジュール（全 8 ファイル・31 コンポーネント）
- `../AmeKit/components/inputs.ame`: `UnifiedSearchBar`, `PillActionButton`, `PathPickerRow`, `NumberStepperRow`, `IconSliderPill`
- `../AmeKit/components/forms.ame`: `ToggleRow`, `UnitSliderRow`, `ReadOnlyCopyRow`, `DangerActionRow`
- `../AmeKit/components/layout.ame`: `AccentHeader`, `SectionDivider`, `LabeledDivider`, `EmptyStateCard`, `KeyValueRow`
- `../AmeKit/components/cards.ame`: `FeatureActionCard`, `StatMetricCard`, `ShortcutHintRow`, `StepProgressHeader`
- `../AmeKit/components/navigation.ame`: `SegmentedBar`, `BreadcrumbBar`, `StatusBadge`, `KbdCap`
- `../AmeKit/components/feedback.ame`: `InlineBanner`, `ConfirmBar`, `MediaTransportRow`, `InspectorCardHeader`
- `../AmeKit/components/media.ame`: `ZoomControlStrip`, `SplitPreviewHeader`, `TimecodeBadge`
- `../AmeKit/components/overlays.ame`: `ModalCardHeader`, `ConfirmDialogCard`, `GuideTourCard`

確認用ショーケース: `../AmeKit/showcase.ame`

## Hirari 側との協力のお願い（どんどん `AmeKit` へ直接書いてください！）

**Hirari 側のエージェント／開発者の皆さんも、遠慮なく `../AmeKit/` へ直接コンポーネントを追加・編集してください！**
「Hirari で作ったけど Kagari や他のファミリーアプリでも使えそう」「このパーツが欲しい」と思ったら、以下のルールでそのまま `../AmeKit/` へ書き足して OK です：

1. **新規部品は `../AmeKit/components/` へ直接追加**:
   - 既存カテゴリ（`inputs.ame`, `forms.ame`, `layout.ame`, `cards.ame`, `navigation.ame`, `feedback.ame`, `media.ame`, `overlays.ame`）に追加するか、必要なら新しいカテゴリファイルを作成。
   - 固定幅 `<svg>` に文字を入れず、`Surface` + `Padding` + `HStack(..., align_items: center)` + `Grow(1)` で文字長・多言語対応を保つ。
2. **`../AmeKit/showcase.ame` と `../AmeKit/README.md` にも 1 行追記**:
   - 追加した部品が一覧とショーケースで確認できるようにする（他アプリへの共有用）。
3. **Hirari 側で再利用できそうな部品の活用**:
   - 設定画面（`ToggleRow`, `DangerActionRow`, `ReadOnlyCopyRow`）、検索・入力（`UnifiedSearchBar`, `IconSliderPill`, `PathPickerRow`）、再生・通知（`MediaTransportRow`, `InlineBanner`, `ConfirmDialogCard`）などをそのまま流用できます。
4. **AmeUI エンジン自体への要望**:
   - レイアウト・`amec` 検査・標準ウィジェット要望は引き続き `../AmeUI/リクエスト.md`（`REQ-561` 〜 `REQ-630` 付近）へ集約しています。
5. **共通利用を壊さないための最低限の運用ルール**:
   - **破壊的変更の回避**: 複数アプリから参照されるため、既存コンポーネントの引数順・必須引数を変える場合は別名（例: `...V2`）にするか、全呼び出し元を確認する。
   - **i18n 対応**: 表示文言はコンポーネント内にハードコードせず引数（`label: String` 等）で受け取り、各アプリ側の `{t.*}` を渡せるようにする。
   - **追加・編集時の検証**: 変更後は `amec check ../AmeKit/showcase.ame` と `amec measure ../AmeKit/showcase.ame --width 480 --height 360`（最小幅）で `layout_overflows: 0` / `clipped_text_pixels: 0` を確認する。
