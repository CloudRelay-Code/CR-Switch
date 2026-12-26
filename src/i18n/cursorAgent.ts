import { useTranslation } from "react-i18next";
import { languageFromLocale, type Language } from "./languages";

const zh = {
  title: "桌面 Agent 代理",
  scope:
    "手选只使用该卡、该模型和已授权的 Key。Auto 可能将本轮工作区上下文和工具结果发给其他勾选的供应商。",
  save: "保存配置",
  unsaved: "有未保存的更改。保存后从下一轮生效。",
  start: "启动代理并打开 Cursor",
  stop: "停止代理",
  stopped: "已停止",
  emptyGroup: "没有找到可用模型。请同步分组，或检查供应商的模型列表。",
  waitingForExit: "等待退出 Cursor",
  starting: "启动中",
  selection:
    "所选模型或参数不在本次连接的菜单中。请在 Cursor 的新对话里重新选择组内模型。",
  history: "当前对话无法续接。请在 Cursor 中新建 Agent 对话。",
  waiting: "等待首个 Agent 请求",
  connected: "已接入",
  failed: "连接失败",
  verify: "已识别 Agent 请求。请在本机记录中核对供应商是否成功响应。",
  reopen:
    "启动前请保存工作并完全退出 Cursor。集成终端可能继承本次启动的代理和临时证书环境变量。停用后，请保存工作并以普通方式重新打开 Cursor。",
  client: "客户端",
  choose: "选择客户端",
  native: "Cursor 原生选择",
  auto: "CR-Switch 多卡路由",
  include: "加入 Auto",
  control: "控制来源",
  fallback:
    "原生菜单的可用性尚未验证。若无菜单，保存后可在此指定单个渠道或多卡路由。原生手选始终优先。",
  noAuto: "Auto 未配置。勾选「加入 Auto」后才能使用多卡路由。",
  up: "上移",
  down: "下移",
  order: "Auto 尝试顺序",
  limit: "最多尝试 {max} 次，共 {count} 个候选。",
  ranked: "根据实时评分排序，同卡先主后备。",
  selectSlot: "为每个渠道至少勾选一个 Key。",
  invalidRetries: "请输入 0 到 5 之间的整数。",
  invalidControl: "所选渠道已失效，请重新选择控制来源。",
  unavailable: "此授权的模型或 Key 已失效。请恢复授权，或取消勾选后重新配置。",
  invalid:
    "请检查渠道和 Key 选择。每个配置最多 512 个渠道，每个渠道最多 64 个 Key。",
  loadError: "无法读取已保存的配置，请重新加载。",
  cardError: "部分卡片无法读取。请重新加载后再保存或启动。",
  statusError: "无法获取代理状态。可以先停止代理，再重新加载。",
  error: "操作失败，请检查授权和客户端状态。",
  saveError: "保存失败，请检查所选卡片和 Key。",
  stopError: "无法确认代理已停止，请重试。",
  noClient: "没有找到可用的 Cursor 客户端。请检查安装后重新加载。",
  running: "Cursor 正在运行。请保存工作并完全退出后再启动。",
  conflict: "检测到代理冲突。请检查现有代理设置后重试。",
  trust: "客户端未能建立临时信任。请检查客户端兼容性。",
  exited: "客户端已退出。请重新启动代理。",
  launch: "启动失败。请检查客户端安装和访问权限。",
  busy: "代理正在运行或清理中。请停止后再试。",
  binding: "授权已变化。请核对模型、地址和 Key 后重新保存。",
  revision: "配置版本已变化。重新加载会放弃本页未保存的修改。",
  helper: "本机辅助程序不可用或连接中断。请检查 CR-Switch 安装后重试。",
  journal: "本机请求记录",
  journalError: "无法读取本机记录。请检查本机数据目录的访问权限。",
  turn: "轮次",
  empty: "暂无本机记录。",
  clear: "清空本机记录",
  confirm: "确认清空",
  clearError: "清空失败。请检查本机数据目录的写入权限。",
  timeout: "上游请求超时",
  noKey: "没有可用的 Key",
  clientWrite: "向客户端回传失败",
  stream: "上游响应格式无效",
};
type CursorAgentText = Record<keyof typeof zh, string>;
export type AgentMessage = keyof CursorAgentText;

const messages: Record<Language, CursorAgentText> = {
  zh,
  "zh-TW": {
    title: "桌面 Agent 代理",
    scope:
      "手選只使用該卡片、模型和已授權的 Key。Auto 可能會將這一輪的工作區內容和工具結果傳送給其他勾選的供應商。",
    save: "儲存設定",
    unsaved: "有尚未儲存的變更。儲存後從下一輪生效。",
    start: "啟動代理並開啟 Cursor",
    stop: "停止代理",
    stopped: "已停止",
    emptyGroup: "找不到可用模型。請同步分組或檢查供應商的模型清單。",
    waitingForExit: "等待結束 Cursor",
    starting: "啟動中",
    selection:
      "這次連線的選單沒有這個模型或參數。請在 Cursor 的新對話重新選擇組內模型。",
    history: "無法延續目前的對話。請在 Cursor 新增 Agent 對話。",
    waiting: "正在等候首個 Agent 請求",
    connected: "已連線",
    failed: "連線失敗",
    verify: "已辨識 Agent 請求。請在本機記錄中核對供應商是否成功回應。",
    reopen:
      "啟動前請儲存工作並完全結束 Cursor。整合式終端機可能繼承本次啟動的代理伺服器與臨時憑證環境變數。停用後，請儲存工作並以一般方式重新開啟 Cursor。",
    client: "用戶端",
    choose: "選擇用戶端",
    native: "Cursor 原生選擇",
    auto: "CR-Switch 多卡路由",
    include: "加入 Auto",
    control: "控制來源",
    fallback:
      "尚未驗證原生選單是否可用。若無選單，可在儲存後在此指定單一管道或多卡路由。原生手選始終優先。",
    noAuto: "Auto 尚未設定。勾選「加入 Auto」後即可使用多卡路由。",
    up: "上移",
    down: "下移",
    order: "Auto 嘗試順序",
    limit: "最多嘗試 {max} 次，共 {count} 個候選。",
    ranked: "依即時評分排序，同一卡片先使用主要 Key，再使用備用 Key。",
    selectSlot: "每個管道至少勾選一個 Key。",
    invalidRetries: "請輸入 0 到 5 之間的整數。",
    invalidControl: "所選管道已失效，請重新選擇控制來源。",
    unavailable: "此授權的模型或 Key 已失效。請恢復授權或取消勾選後重新設定。",
    invalid:
      "請檢查所選管道和 Key。每份設定最多 512 個管道，每個管道最多 64 個 Key。",
    loadError: "無法讀取已儲存的設定，請重新載入。",
    cardError: "部分卡片無法讀取。請重新載入後再儲存或啟動。",
    statusError: "無法取得代理狀態。可以先停止代理，再重新載入。",
    error: "操作失敗，請檢查授權和用戶端狀態。",
    saveError: "儲存失敗，請檢查所選卡片和 Key。",
    stopError: "無法確認代理已停止，請重試。",
    noClient: "找不到可用的 Cursor 用戶端。請檢查安裝後重新載入。",
    running: "Cursor 正在執行。請儲存工作並完全結束後再啟動。",
    conflict: "偵測到代理衝突。請檢查現有代理設定後重試。",
    trust: "用戶端無法建立暫時信任。請檢查用戶端相容性。",
    exited: "用戶端已結束。請重新啟動代理。",
    launch: "啟動失敗。請檢查用戶端安裝和存取權限。",
    busy: "代理正在執行或清理中。請停止後再試。",
    binding: "授權已變更。請核對模型、位址和 Key 後重新儲存。",
    revision: "設定版本已變更。重新載入將捨棄此頁尚未儲存的變更。",
    helper: "本機輔助程式無法使用或連線中斷。請檢查 CR-Switch 安裝後重試。",
    journal: "本機請求記錄",
    journalError: "無法讀取本機記錄。請檢查本機資料夾的存取權限。",
    turn: "輪次",
    empty: "尚無本機記錄。",
    clear: "清空本機記錄",
    confirm: "確認清空",
    clearError: "清空失敗。請檢查本機資料夾的寫入權限。",
    timeout: "上游請求逾時",
    noKey: "沒有可用的 Key",
    clientWrite: "回傳至用戶端失敗",
    stream: "上游回應格式無效",
  },
  en: {
    title: "Desktop Agent proxy",
    scope:
      "Manual selection uses only that card, model and approved keys. Auto may share this turn’s workspace context and tool results with other selected providers.",
    save: "Save configuration",
    unsaved: "Unsaved changes. Save to apply them from the next turn.",
    start: "Start proxy and open Cursor",
    stop: "Stop proxy",
    stopped: "Stopped",
    emptyGroup:
      "No available models. Sync groups or check the provider's model catalog.",
    waitingForExit: "Waiting for Cursor to quit",
    starting: "Starting",
    selection:
      "That model or option is outside this session’s menu. Choose a group model in a new Cursor chat.",
    history:
      "This conversation cannot resume. Start a new Agent chat in Cursor.",
    waiting: "Waiting for the first Agent request",
    connected: "Connected",
    failed: "Connection failed",
    verify:
      "Agent request detected. Check local records for the provider’s response.",
    reopen:
      "Save your work and quit Cursor completely before starting. Integrated terminals may inherit this session’s proxy and temporary certificate environment variables. After stopping, save your work and reopen Cursor normally.",
    client: "Client",
    choose: "Choose a client",
    native: "Cursor native selection",
    auto: "CR-Switch multi-card routing",
    include: "Include in Auto",
    control: "Selection source",
    fallback:
      "Native menu support is unverified. If the menu is missing, save first, then choose one channel or multiple cards here. Manual selection in Cursor takes priority.",
    noAuto:
      "Auto is unconfigured. Include a channel in Auto to enable multi-card routing.",
    up: "Move up",
    down: "Move down",
    order: "Auto attempt order",
    limit: "Up to {max} attempts across {count} candidates.",
    ranked:
      "Live scores determine the order. Each card tries its primary key before backups.",
    selectSlot: "Select at least one key for each channel.",
    invalidRetries: "Enter an integer from 0 to 5.",
    invalidControl:
      "The selected channel is unavailable. Choose another selection source.",
    unavailable:
      "This model or key is unavailable. Restore access or deselect this channel and configure it again.",
    invalid:
      "Check the selected channels and keys. Each configuration supports up to 512 channels and 64 keys per channel.",
    loadError: "Couldn’t read the saved configuration. Reload to try again.",
    cardError:
      "Some cards couldn’t be loaded. Reload before saving or starting.",
    statusError:
      "Proxy status is unavailable. You can stop the proxy and reload.",
    error: "The operation failed. Check authorization and client status.",
    saveError: "Save failed. Check the selected cards and keys.",
    stopError: "Couldn’t confirm the proxy stopped. Try again.",
    noClient:
      "No supported Cursor client found. Check the installation and reload.",
    running:
      "Cursor is running. Save your work and quit completely before starting.",
    conflict:
      "Proxy conflict detected. Check existing proxy settings before retrying.",
    trust:
      "The client couldn’t establish temporary trust. Check client compatibility.",
    exited: "The client exited. Start the proxy again.",
    launch: "Launch failed. Check the client installation and permissions.",
    busy: "The proxy is running or shutting down. Stop it before retrying.",
    binding:
      "Authorization changed. Review the models, hosts and keys, then save again.",
    revision:
      "The saved configuration changed. Reloading discards unsaved edits on this page.",
    helper:
      "The local helper is unavailable or disconnected. Check your CR-Switch installation and retry.",
    journal: "Local request history",
    journalError:
      "Couldn’t read local records. Check access to the local data folder.",
    turn: "Turn",
    empty: "No local requests yet.",
    clear: "Clear local records",
    confirm: "Confirm clearing",
    clearError:
      "Couldn’t clear records. Check write access to the local data folder.",
    timeout: "Upstream timed out",
    noKey: "No eligible key",
    clientWrite: "Couldn’t send the response to the client",
    stream: "Invalid upstream response",
  },
  de: {
    title: "Proxy für den Desktop-Agenten",
    scope:
      "Bei manueller Auswahl werden nur die gewählte Karte, das Modell und freigegebene Schlüssel verwendet. Auto kann den Arbeitskontext und die Werkzeugergebnisse dieser Runde an weitere ausgewählte Anbieter senden.",
    save: "Konfiguration speichern",
    unsaved:
      "Ungespeicherte Änderungen. Nach dem Speichern gelten sie ab der nächsten Runde.",
    start: "Proxy starten und Cursor öffnen",
    stop: "Proxy stoppen",
    stopped: "Gestoppt",
    emptyGroup:
      "Keine verfügbaren Modelle. Gruppen abgleichen oder den Modellkatalog prüfen.",
    waitingForExit: "Warten auf das Beenden von Cursor",
    starting: "Startet",
    selection:
      "Modell oder Option fehlt im aktuellen Menü. Wähle in einem neuen Cursor-Chat ein Modell der Gruppe.",
    history:
      "Dieser Chat lässt sich nicht fortsetzen. Starte einen neuen Agent-Chat in Cursor.",
    waiting: "Warten auf die erste Agent-Anfrage",
    connected: "Verbunden",
    failed: "Verbindung fehlgeschlagen",
    verify:
      "Agent-Anfrage erkannt. Prüfen Sie die Antwort des Anbieters im lokalen Verlauf.",
    reopen:
      "Speichern Sie Ihre Arbeit und beenden Sie Cursor vor dem Start vollständig. Integrierte Terminals können die Umgebungsvariablen für den Proxy und das temporäre Zertifikat dieser Sitzung übernehmen. Speichern Sie nach dem Stoppen erneut und öffnen Sie Cursor wie gewohnt.",
    client: "Client",
    choose: "Client auswählen",
    native: "Auswahl in Cursor",
    auto: "Mehrere Karten über CR-Switch",
    include: "In Auto aufnehmen",
    control: "Auswahl über",
    fallback:
      "Die Unterstützung des Cursor-Menüs ist unbestätigt. Fehlt es, wählen Sie nach dem Speichern hier einen Kanal oder mehrere Karten. Die manuelle Auswahl in Cursor hat Vorrang.",
    noAuto:
      "Auto ist nicht eingerichtet. Nehmen Sie einen Kanal in Auto auf, um mehrere Karten zu verwenden.",
    up: "Nach oben",
    down: "Nach unten",
    order: "Reihenfolge für Auto",
    limit: "Höchstens {max} Versuche bei {count} Kandidaten.",
    ranked:
      "Die aktuelle Bewertung bestimmt die Reihenfolge. Pro Karte wird zuerst der Hauptschlüssel versucht.",
    selectSlot: "Wählen Sie mindestens einen Schlüssel pro Kanal.",
    invalidRetries: "Geben Sie eine ganze Zahl von 0 bis 5 ein.",
    invalidControl:
      "Dieser Kanal ist nicht mehr verfügbar. Ändern Sie die Auswahl.",
    unavailable:
      "Modell oder Schlüssel nicht verfügbar. Stellen Sie den Zugriff wieder her oder wählen Sie den Kanal ab und richten Sie ihn erneut ein.",
    invalid:
      "Prüfen Sie Kanäle und Schlüssel. Bis zu 512 Kanäle mit je 64 Schlüsseln sind zulässig.",
    loadError:
      "Konfiguration konnte nicht gelesen werden. Laden Sie sie erneut.",
    cardError:
      "Einige Karten fehlen. Laden Sie sie vor dem Speichern oder Starten erneut.",
    statusError:
      "Proxy-Status unbekannt. Sie können den Proxy stoppen und neu laden.",
    error: "Vorgang fehlgeschlagen. Prüfen Sie Freigaben und Client-Status.",
    saveError: "Speichern fehlgeschlagen. Prüfen Sie Karten und Schlüssel.",
    stopError: "Stopp konnte nicht bestätigt werden. Versuchen Sie es erneut.",
    noClient:
      "Kein kompatibler Cursor-Client gefunden. Prüfen Sie die Installation und laden Sie neu.",
    running:
      "Cursor läuft bereits. Speichern Sie Ihre Arbeit und beenden Sie Cursor vollständig.",
    conflict:
      "Proxy-Konflikt erkannt. Prüfen Sie die vorhandenen Proxy-Einstellungen.",
    trust:
      "Temporäres Vertrauen konnte nicht hergestellt werden. Prüfen Sie die Client-Kompatibilität.",
    exited: "Der Client wurde beendet. Starten Sie den Proxy erneut.",
    launch:
      "Start fehlgeschlagen. Prüfen Sie Client-Installation und Zugriffsrechte.",
    busy: "Der Proxy läuft oder wird beendet. Stoppen Sie ihn und versuchen Sie es erneut.",
    binding:
      "Freigaben geändert. Prüfen Sie Modelle, Zieladressen und Schlüssel und speichern Sie erneut.",
    revision:
      "Konfiguration geändert. Beim Neuladen gehen ungespeicherte Änderungen verloren.",
    helper:
      "Das lokale Hilfsprogramm ist nicht erreichbar. Prüfen Sie die CR-Switch-Installation.",
    journal: "Lokaler Anfrageverlauf",
    journalError:
      "Verlauf nicht lesbar. Prüfen Sie die Zugriffsrechte für den Datenordner.",
    turn: "Runde",
    empty: "Noch keine lokalen Anfragen.",
    clear: "Lokalen Verlauf löschen",
    confirm: "Löschen bestätigen",
    clearError:
      "Löschen fehlgeschlagen. Prüfen Sie die Schreibrechte im Datenordner.",
    timeout: "Zeitüberschreitung beim Anbieter",
    noKey: "Kein geeigneter Schlüssel",
    clientWrite: "Antwort konnte nicht an den Client gesendet werden",
    stream: "Ungültige Antwort des Anbieters",
  },
  ja: {
    title: "デスクトップ Agent プロキシ",
    scope:
      "手動選択では指定したカード、モデル、許可済みのキーのみを使います。Auto では今回のワークスペースのコンテキストとツールの結果が、選択した他のプロバイダーにも送信される場合があります。",
    save: "設定を保存",
    unsaved: "未保存の変更があります。保存すると次のターンから適用されます。",
    start: "プロキシを起動して Cursor を開く",
    stop: "プロキシを停止",
    stopped: "停止中",
    emptyGroup:
      "利用可能なモデルがありません。グループを同期するか、モデル一覧を確認してください。",
    waitingForExit: "Cursor の終了待ち",
    starting: "起動中",
    selection:
      "モデルまたは設定が現在のメニューにありません。新しいチャットでグループ内のモデルを選び直してください。",
    history:
      "この会話は再開できません。Cursor で新しい Agent チャットを開いてください。",
    waiting: "最初の Agent リクエストを待機中",
    connected: "接続済み",
    failed: "接続失敗",
    verify:
      "Agent リクエストを検出しました。プロバイダーの応答はローカル履歴で確認してください。",
    reopen:
      "開始前に作業を保存し、Cursor を完全に終了してください。統合ターミナルは、このセッションのプロキシと一時証明書の環境変数を引き継ぐことがあります。停止後も作業を保存し、通常の方法で Cursor を開き直してください。",
    client: "クライアント",
    choose: "クライアントを選択",
    native: "Cursor の標準メニュー",
    auto: "CR-Switch の複数カードルーティング",
    include: "Auto に含める",
    control: "選択元",
    fallback:
      "標準メニューの対応状況は未確認です。メニューがない場合は保存後にここで単一チャネルまたは複数カードを選択できます。Cursor の手動選択が常に優先されます。",
    noAuto:
      "Auto は未設定です。複数カードを使うには「Auto に含める」を選択してください。",
    up: "上へ",
    down: "下へ",
    order: "Auto の試行順序",
    limit: "最大 {max} 回試行、候補は {count} 件です。",
    ranked:
      "現在のスコア順で選択します。各カードではメインキーを予備キーより先に試します。",
    selectSlot: "各チャネルでキーを 1 つ以上選択してください。",
    invalidRetries: "0 から 5 の整数を入力してください。",
    invalidControl:
      "選択したチャネルが無効です。別の選択元を指定してください。",
    unavailable:
      "このモデルまたはキーは利用できません。権限を復元するか、選択を解除して再設定してください。",
    invalid:
      "チャネルとキーを確認してください。設定ごとに最大 512 チャネル、チャネルごとに最大 64 キーまでです。",
    loadError: "保存済みの設定を読み取れません。再読み込みしてください。",
    cardError:
      "一部のカードを読み取れません。再読み込み後に保存または起動してください。",
    statusError:
      "プロキシの状態を確認できません。プロキシを停止して再読み込みできます。",
    error: "操作に失敗しました。権限とクライアントの状態を確認してください。",
    saveError: "保存に失敗しました。カードとキーを確認してください。",
    stopError: "停止を確認できません。もう一度お試しください。",
    noClient:
      "対応する Cursor が見つかりません。インストールを確認して再読み込みしてください。",
    running:
      "Cursor が実行中です。作業を保存し、完全に終了してから起動してください。",
    conflict:
      "プロキシが競合しています。既存のプロキシ設定を確認してください。",
    trust:
      "一時的な信頼を確立できません。クライアントの互換性を確認してください。",
    exited: "クライアントが終了しました。プロキシを再起動してください。",
    launch: "起動に失敗しました。インストールとアクセス権を確認してください。",
    busy: "プロキシが動作中または終了処理中です。停止後に再試行してください。",
    binding:
      "権限が変更されました。モデル、接続先、キーを確認して再保存してください。",
    revision:
      "設定が変更されました。再読み込みすると未保存の編集は失われます。",
    helper:
      "ローカルヘルパーを利用できないか、接続が切れました。CR-Switch のインストールを確認してください。",
    journal: "ローカルのリクエスト履歴",
    journalError:
      "履歴を読み取れません。ローカルデータフォルダーの権限を確認してください。",
    turn: "ターン",
    empty: "履歴はまだありません。",
    clear: "ローカル履歴を消去",
    confirm: "消去を確定",
    clearError:
      "消去できません。データフォルダーの書き込み権限を確認してください。",
    timeout: "上流のタイムアウト",
    noKey: "利用できるキーがありません",
    clientWrite: "クライアントへ応答を送信できませんでした",
    stream: "上流の応答形式が無効です",
  },
  ko: {
    title: "데스크톱 Agent 프록시",
    scope:
      "직접 선택하면 해당 카드, 모델, 승인된 키만 사용합니다. Auto는 이번 턴의 작업 공간 맥락과 도구 결과를 선택한 다른 공급자에게도 보낼 수 있습니다.",
    save: "설정 저장",
    unsaved:
      "저장하지 않은 변경 사항이 있습니다. 저장하면 다음 턴부터 적용됩니다.",
    start: "프록시 시작 및 Cursor 열기",
    stop: "프록시 중지",
    stopped: "중지됨",
    emptyGroup:
      "사용 가능한 모델이 없습니다. 그룹을 동기화하거나 모델 목록을 확인하세요.",
    waitingForExit: "Cursor 종료 대기 중",
    starting: "시작 중",
    selection:
      "선택한 모델이나 옵션이 현재 메뉴에 없습니다. 새 대화에서 그룹 모델을 다시 선택하세요.",
    history:
      "이 대화를 이어갈 수 없습니다. Cursor에서 새 Agent 대화를 시작하세요.",
    waiting: "첫 Agent 요청 대기 중",
    connected: "연결됨",
    failed: "연결 실패",
    verify:
      "Agent 요청을 감지했습니다. 로컬 기록에서 공급자의 응답을 확인하세요.",
    reopen:
      "시작 전에 작업을 저장하고 Cursor를 완전히 종료하세요. 통합 터미널이 이번 세션의 프록시 및 임시 인증서 환경 변수를 상속할 수 있습니다. 중지한 후에는 작업을 저장하고 평소대로 Cursor를 다시 여세요.",
    client: "클라이언트",
    choose: "클라이언트 선택",
    native: "Cursor 기본 메뉴",
    auto: "CR-Switch 다중 카드 라우팅",
    include: "Auto에 포함",
    control: "선택 방식",
    fallback:
      "기본 메뉴 지원 여부는 확인되지 않았습니다. 메뉴가 없으면 저장한 후 여기서 단일 채널 또는 여러 카드를 선택하세요. Cursor에서 직접 선택한 항목이 항상 우선합니다.",
    noAuto:
      "Auto가 설정되지 않았습니다. 여러 카드를 사용하려면 ‘Auto에 포함’을 선택하세요.",
    up: "위로",
    down: "아래로",
    order: "Auto 시도 순서",
    limit: "최대 {max}회 시도, 후보 {count}개.",
    ranked:
      "실시간 점수순으로 정렬합니다. 카드마다 기본 키를 먼저 시도하고 예비 키를 사용합니다.",
    selectSlot: "채널별로 키를 하나 이상 선택하세요.",
    invalidRetries: "0에서 5 사이의 정수를 입력하세요.",
    invalidControl: "선택한 채널을 사용할 수 없습니다. 선택 방식을 변경하세요.",
    unavailable:
      "이 모델 또는 키를 사용할 수 없습니다. 권한을 복원하거나 선택을 해제하고 다시 설정하세요.",
    invalid:
      "채널과 키를 확인하세요. 설정당 최대 512개 채널, 채널당 최대 64개 키를 사용할 수 있습니다.",
    loadError: "저장된 설정을 읽지 못했습니다. 다시 불러오세요.",
    cardError:
      "일부 카드를 불러오지 못했습니다. 저장하거나 시작하기 전에 다시 불러오세요.",
    statusError:
      "프록시 상태를 확인할 수 없습니다. 프록시를 중지하고 다시 불러올 수 있습니다.",
    error: "작업에 실패했습니다. 권한과 클라이언트 상태를 확인하세요.",
    saveError: "저장에 실패했습니다. 선택한 카드와 키를 확인하세요.",
    stopError: "중지 여부를 확인할 수 없습니다. 다시 시도하세요.",
    noClient:
      "지원되는 Cursor 클라이언트가 없습니다. 설치를 확인하고 다시 불러오세요.",
    running:
      "Cursor가 실행 중입니다. 작업을 저장하고 완전히 종료한 후 시작하세요.",
    conflict:
      "프록시 충돌이 감지되었습니다. 기존 프록시 설정을 확인하고 다시 시도하세요.",
    trust: "임시 신뢰를 설정할 수 없습니다. 클라이언트 호환성을 확인하세요.",
    exited: "클라이언트가 종료되었습니다. 프록시를 다시 시작하세요.",
    launch: "시작에 실패했습니다. 클라이언트 설치와 권한을 확인하세요.",
    busy: "프록시가 실행 중이거나 종료 중입니다. 중지한 후 다시 시도하세요.",
    binding:
      "권한이 변경되었습니다. 모델, 주소, 키를 확인하고 다시 저장하세요.",
    revision:
      "설정 버전이 변경되었습니다. 다시 불러오면 저장하지 않은 변경 사항이 사라집니다.",
    helper:
      "로컬 도우미를 사용할 수 없거나 연결이 끊겼습니다. CR-Switch 설치를 확인하고 다시 시도하세요.",
    journal: "로컬 요청 기록",
    journalError:
      "로컬 기록을 읽지 못했습니다. 데이터 폴더 접근 권한을 확인하세요.",
    turn: "턴",
    empty: "아직 로컬 기록이 없습니다.",
    clear: "로컬 기록 지우기",
    confirm: "지우기 확인",
    clearError: "기록을 지우지 못했습니다. 데이터 폴더 쓰기 권한을 확인하세요.",
    timeout: "업스트림 요청 시간 초과",
    noKey: "사용 가능한 키 없음",
    clientWrite: "클라이언트에 응답을 보내지 못했습니다",
    stream: "잘못된 업스트림 응답 형식",
  },
  ru: {
    title: "Прокси для настольного Agent",
    scope:
      "При ручном выборе используются только эта карточка, модель и разрешённые ключи. Auto может передать контекст рабочей области и результаты инструментов этого хода другим выбранным поставщикам.",
    save: "Сохранить настройки",
    unsaved:
      "Есть несохранённые изменения. Сохраните их, чтобы применить со следующего хода.",
    start: "Запустить прокси и открыть Cursor",
    stop: "Остановить прокси",
    stopped: "Остановлен",
    emptyGroup:
      "Нет доступных моделей. Обновите группы или проверьте список моделей.",
    waitingForExit: "Ожидание выхода из Cursor",
    starting: "Запуск",
    selection:
      "В текущем меню нет такой модели или параметра. Выберите модель группы в новом чате.",
    history: "Продолжить диалог невозможно. Создайте новый чат Agent в Cursor.",
    waiting: "Ожидание первого запроса Agent",
    connected: "Подключено",
    failed: "Ошибка подключения",
    verify:
      "Обнаружен запрос Agent. Проверьте ответ поставщика в локальном журнале.",
    reopen:
      "Перед запуском сохраните работу и полностью закройте Cursor. Встроенные терминалы могут унаследовать переменные окружения для прокси и временного сертификата этого сеанса. После остановки сохраните работу и откройте Cursor обычным способом.",
    client: "Клиент",
    choose: "Выберите клиент",
    native: "Выбор в Cursor",
    auto: "Несколько карточек в CR-Switch",
    include: "Включить в Auto",
    control: "Способ выбора",
    fallback:
      "Поддержка меню Cursor пока не подтверждена. Если меню нет, после сохранения выберите здесь канал или несколько карточек. Ручной выбор в Cursor имеет приоритет.",
    noAuto:
      "Auto не настроен. Для работы с несколькими карточками включите канал в Auto.",
    up: "Вверх",
    down: "Вниз",
    order: "Порядок попыток Auto",
    limit: "Максимум попыток — {max}, кандидатов — {count}.",
    ranked:
      "Порядок зависит от текущих оценок. Сначала используется основной ключ карточки, затем резервные.",
    selectSlot: "Выберите хотя бы один ключ для каждого канала.",
    invalidRetries: "Введите целое число от 0 до 5.",
    invalidControl: "Выбранный канал недоступен. Измените способ выбора.",
    unavailable:
      "Модель или ключ недоступны. Восстановите доступ или снимите отметку и настройте канал заново.",
    invalid:
      "Проверьте каналы и ключи. Допускается до 512 каналов и до 64 ключей на канал.",
    loadError: "Не удалось прочитать настройки. Загрузите их заново.",
    cardError:
      "Часть карточек не загружена. Обновите данные перед сохранением или запуском.",
    statusError:
      "Статус прокси неизвестен. Можно остановить прокси и обновить данные.",
    error: "Ошибка операции. Проверьте разрешения и состояние клиента.",
    saveError: "Не удалось сохранить. Проверьте карточки и ключи.",
    stopError: "Не удалось подтвердить остановку. Повторите попытку.",
    noClient:
      "Поддерживаемый клиент Cursor не найден. Проверьте установку и обновите данные.",
    running:
      "Cursor уже запущен. Сохраните работу и полностью закройте Cursor.",
    conflict: "Обнаружен конфликт прокси. Проверьте текущие настройки прокси.",
    trust:
      "Не удалось установить временное доверие. Проверьте совместимость клиента.",
    exited: "Клиент закрылся. Запустите прокси заново.",
    launch: "Ошибка запуска. Проверьте установку клиента и права доступа.",
    busy: "Прокси работает или завершает работу. Остановите его и повторите попытку.",
    binding:
      "Разрешения изменились. Проверьте модели, адреса и ключи и сохраните настройки заново.",
    revision:
      "Версия настроек изменилась. При обновлении несохранённые правки будут потеряны.",
    helper:
      "Локальная служба недоступна или отключена. Проверьте установку CR-Switch.",
    journal: "Локальный журнал запросов",
    journalError:
      "Не удалось прочитать журнал. Проверьте доступ к папке данных.",
    turn: "Ход",
    empty: "Локальных запросов пока нет.",
    clear: "Очистить локальный журнал",
    confirm: "Подтвердить очистку",
    clearError: "Ошибка очистки. Проверьте права записи в папке данных.",
    timeout: "Истекло время ожидания ответа",
    noKey: "Нет доступного ключа",
    clientWrite: "Не удалось передать ответ клиенту",
    stream: "Неверный формат ответа поставщика",
  },
  tr: {
    title: "Masaüstü Agent proxy’si",
    scope:
      "Elle seçim yalnızca seçilen kartı, modeli ve izin verilen anahtarları kullanır. Auto bu turdaki çalışma alanı bağlamını ve araç sonuçlarını seçili diğer sağlayıcılara da gönderebilir.",
    save: "Yapılandırmayı kaydet",
    unsaved:
      "Kaydedilmemiş değişiklikler var. Kaydettikten sonra sonraki turda geçerli olur.",
    start: "Proxy’yi başlat ve Cursor’ı aç",
    stop: "Proxy’yi durdur",
    stopped: "Durduruldu",
    emptyGroup:
      "Model bulunamadı. Grupları eşitleyin veya sağlayıcının model listesini kontrol edin.",
    waitingForExit: "Cursor’ın kapanması bekleniyor",
    starting: "Başlatılıyor",
    selection:
      "Model veya seçenek bu oturumun menüsünde yok. Yeni bir sohbette bir grup modeli seçin.",
    history:
      "Bu sohbete devam edilemiyor. Cursor’da yeni bir Agent sohbeti açın.",
    waiting: "İlk Agent isteği bekleniyor",
    connected: "Bağlandı",
    failed: "Bağlantı başarısız",
    verify:
      "Agent isteği algılandı. Sağlayıcının yanıtını yerel kayıtlardan kontrol edin.",
    reopen:
      "Başlatmadan önce çalışmanızı kaydedip Cursor’ı tamamen kapatın. Entegre terminaller bu oturumun proxy ve geçici sertifika ortam değişkenlerini devralabilir. Durdurduktan sonra çalışmanızı kaydedip Cursor’ı normal şekilde yeniden açın.",
    client: "İstemci",
    choose: "İstemci seçin",
    native: "Cursor menüsünden seçim",
    auto: "CR-Switch ile çoklu kart yönlendirmesi",
    include: "Auto’ya ekle",
    control: "Seçim kaynağı",
    fallback:
      "Cursor menüsü desteği doğrulanmadı. Menü yoksa kaydettikten sonra buradan tek kanal veya birden fazla kart seçin. Cursor’da elle yapılan seçim önceliklidir.",
    noAuto:
      "Auto yapılandırılmadı. Çoklu kart yönlendirmesi için Auto’ya bir kanal ekleyin.",
    up: "Yukarı taşı",
    down: "Aşağı taşı",
    order: "Auto deneme sırası",
    limit: "En fazla {max} deneme, toplam {count} aday.",
    ranked:
      "Sıralama anlık puanlara göre yapılır. Her kartta önce birincil, sonra yedek anahtarlar denenir.",
    selectSlot: "Her kanal için en az bir anahtar seçin.",
    invalidRetries: "0 ile 5 arasında bir tam sayı girin.",
    invalidControl:
      "Seçili kanal kullanılamıyor. Başka bir seçim kaynağı belirleyin.",
    unavailable:
      "Bu model veya anahtar kullanılamıyor. Erişimi geri yükleyin ya da kanal seçimini kaldırıp yeniden yapılandırın.",
    invalid:
      "Kanalları ve anahtarları kontrol edin. En fazla 512 kanal ve kanal başına 64 anahtar desteklenir.",
    loadError: "Kayıtlı yapılandırma okunamadı. Yeniden yükleyin.",
    cardError:
      "Bazı kartlar yüklenemedi. Kaydetmeden veya başlatmadan önce yeniden yükleyin.",
    statusError:
      "Proxy durumu alınamadı. Proxy’yi durdurup yeniden yükleyebilirsiniz.",
    error: "İşlem başarısız. Yetkileri ve istemcinin durumunu kontrol edin.",
    saveError: "Kaydedilemedi. Seçili kartları ve anahtarları kontrol edin.",
    stopError: "Proxy’nin durduğu doğrulanamadı. Tekrar deneyin.",
    noClient:
      "Desteklenen Cursor istemcisi bulunamadı. Kurulumu kontrol edip yeniden yükleyin.",
    running: "Cursor çalışıyor. Çalışmanızı kaydedip Cursor’ı tamamen kapatın.",
    conflict:
      "Proxy çakışması algılandı. Mevcut proxy ayarlarını kontrol edin.",
    trust:
      "Geçici güven ilişkisi kurulamadı. İstemci uyumluluğunu kontrol edin.",
    exited: "İstemci kapandı. Proxy’yi yeniden başlatın.",
    launch:
      "Başlatılamadı. İstemci kurulumunu ve erişim izinlerini kontrol edin.",
    busy: "Proxy çalışıyor veya kapanıyor. Durdurup tekrar deneyin.",
    binding:
      "Yetkiler değişti. Modelleri, adresleri ve anahtarları kontrol edip yeniden kaydedin.",
    revision:
      "Yapılandırma değişti. Yeniden yüklediğinizde kaydedilmemiş değişiklikler kaybolur.",
    helper:
      "Yerel yardımcı program kullanılamıyor veya bağlantısı koptu. CR-Switch kurulumunu kontrol edin.",
    journal: "Yerel istek geçmişi",
    journalError:
      "Yerel kayıtlar okunamadı. Veri klasörünün erişim izinlerini kontrol edin.",
    turn: "Tur",
    empty: "Henüz yerel istek yok.",
    clear: "Yerel kayıtları temizle",
    confirm: "Temizlemeyi onayla",
    clearError:
      "Kayıtlar temizlenemedi. Veri klasörüne yazma izinlerini kontrol edin.",
    timeout: "Sağlayıcı zaman aşımı",
    noKey: "Kullanılabilir anahtar yok",
    clientWrite: "Yanıt istemciye gönderilemedi",
    stream: "Geçersiz sağlayıcı yanıtı",
  },
};

export function useCursorAgentText() {
  const { i18n } = useTranslation();
  return messages[
    languageFromLocale(i18n?.resolvedLanguage ?? i18n?.language ?? "en")
  ];
}

// Codes can arrive as strings from Tauri or as the status of a supervised process.
// Never render a raw error, URL or upstream response.
export function agentProblem(
  error: unknown,
  fallback: AgentMessage = "error",
): AgentMessage {
  switch (error instanceof Error ? error.message : error) {
    case "cursorAlreadyRunning":
      return "running";
    case "cursorAgentNoClient":
      return "noClient";
    case "cursorAgentProxyConflict":
      return "conflict";
    case "cursorAgentTrust":
      return "trust";
    case "cursorAgentClientExited":
      return "exited";
    case "cursorAgentLaunch":
      return "launch";
    case "cursorAgentEmptyGroup":
      return "emptyGroup";
    case "cursorAgentSelection":
      return "selection";
    case "cursorAgentHistory":
      return "history";
    case "cursorAgentBinding":
    case "cursorAgentModelMissing":
    case "cursorAgentEndpoint":
      return "binding";
    case "cursorAgentRevision":
      return "revision";
    case "cursorAgentProfile":
      return "invalid";
    case "cursorAgentBusy":
      return "busy";
    case "cursorHelperUnavailable":
    case "cursorHelperPipe":
    case "cursorHelperTimeout":
      return "helper";
    case "cursorAgentJournal":
      return "journalError";
    default:
      return fallback;
  }
}
