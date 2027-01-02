import { useTranslation } from "react-i18next";
import { languageFromLocale, type Language } from "./languages";

const zh = {
  connect: "连接并启动 Cursor",
  stop: "断开连接",
  selected: "已选择",
  picker: "请在 Cursor 新建 Agent 对话，选「CRS · 模型名」或 Auto。",
  catalog: "Cursor 已请求模型列表",
  noCatalog:
    "还没收到 Cursor 的模型列表请求。若对话报错，请保存工作并完全退出 Cursor，再从本页连接。",
  waiting: "等待首次请求",
  started: "已启动",
  last: "最近请求",
  discover: "模型 ID 可留空，连接时自动获取模型列表。",
  direct:
    "直连只通过本机代理使用这一行的主 Key。在 Cursor 中选择组内模型，Auto 使用本组默认模型。",
  route:
    "按加入顺序添加整组。Auto 可能把本轮上下文和工具结果发给选中的其他供应商。",
  stack: "把所选分组的模型合并到 Cursor 菜单。请手动选模型，聚合不启用 Auto。",
  replace: "应用后将替换高级设置中的渠道列表，只使用所选行的主 Key。",
  count: "{n} 个模型",
  sync: "同步分组",
  syncFailed: "同步失败，请稍后重试。",
  quitHint: "请保存工作并完全退出 Cursor。两分钟内退出后会自动重新打开并连接。",
  reopen: "请完全退出本次启动的 Cursor，再正常打开。",
  advanced: "高级设置",
  switch: "切换到所选分组",
  missing: "上次选择的分组已不可用，请重新选择。",
  empty: "请同步 CloudRelay 分组，或添加自己的供应商。",
  pending: "请先保存或取消高级设置中的更改。",
};

const messages: Record<Language, Record<keyof typeof zh, string>> = {
  zh,
  "zh-TW": {
    connect: "連線並啟動 Cursor",
    stop: "中斷連線",
    selected: "已選擇",
    picker: "請在 Cursor 新增 Agent 對話，選「CRS · 模型名稱」或 Auto。",
    catalog: "Cursor 已請求模型清單",
    noCatalog:
      "尚未收到 Cursor 的模型清單請求。若對話報錯，請儲存工作並完全退出 Cursor，再從這裡連線。",
    waiting: "等待首次請求",
    started: "已啟動",
    last: "最近請求",
    discover: "模型 ID 可留空，連線時自動取得模型清單。",
    direct:
      "直連透過本機代理只用這一列的主 Key。在 Cursor 中選擇組內模型，Auto 使用本組預設模型。",
    route:
      "依加入順序新增整組。Auto 可能將本輪上下文和工具結果傳給選取的其他供應商。",
    stack: "合併所選組的模型到 Cursor 選單。請手動選擇模型，聚合不啟用 Auto。",
    replace: "套用後將取代進階設定中的渠道清單，只使用所選列的主 Key。",
    count: "{n} 個模型",
    sync: "同步分組",
    syncFailed: "同步失敗，請稍後重試。",
    quitHint:
      "請儲存工作並完全結束 Cursor。兩分鐘內結束後會自動重新開啟並連線。",
    reopen: "請完全結束本次啟動的 Cursor，再正常開啟。",
    advanced: "進階設定",
    switch: "切換到所選分組",
    missing: "上次選擇的分組已無法使用，請重新選擇。",
    empty: "請同步 CloudRelay 分組，或新增自己的供應商。",
    pending: "請先儲存或取消進階設定中的變更。",
  },
  en: {
    connect: "Connect and launch Cursor",
    stop: "Disconnect",
    selected: "Selected",
    picker:
      "Start a new Cursor Agent chat and select “CRS · model name” or Auto.",
    catalog: "Cursor requested the model list",
    noCatalog:
      "No model list request from Cursor yet. If chat fails, save your work, quit Cursor completely, then connect here again.",
    waiting: "Waiting for first request",
    started: "Running",
    last: "Last request",
    discover: "Model ID is optional. Models load when you connect.",
    direct:
      "Direct uses only this row’s primary key through the local proxy. Choose a model in Cursor. Auto uses the group default.",
    route:
      "Add whole groups in order. Auto may send this turn’s context and tool results to other selected providers.",
    stack:
      "Combine selected groups in the Cursor menu. Choose a model manually. Auto is off.",
    replace:
      "Applying replaces the advanced channel list and uses only the selected primary keys.",
    count: "Models ({n})",
    sync: "Sync groups",
    syncFailed: "Sync failed. Try again later.",
    quitHint:
      "Save your work and quit Cursor within two minutes. It will reopen and connect automatically.",
    reopen: "Quit this instance of Cursor completely and reopen it normally.",
    advanced: "Advanced settings",
    switch: "Use selected group",
    missing: "Your previous group is unavailable. Choose another.",
    empty: "Sync CloudRelay groups or add your own provider.",
    pending: "Save or discard your advanced changes first.",
  },
  de: {
    connect: "Verbinden und Cursor starten",
    stop: "Trennen",
    selected: "Ausgewählt",
    picker: "Im neuen Cursor-Agent-Chat „CRS · Modellname“ oder Auto wählen.",
    catalog: "Cursor hat die Modellliste angefordert",
    noCatalog:
      "Cursor hat noch keine Modellliste angefordert. Bei Fehlern Arbeit speichern, Cursor vollständig beenden und hier erneut verbinden.",
    waiting: "Erste Anfrage ausstehend",
    started: "Gestartet",
    last: "Letzte Anfrage",
    discover:
      "Die Modell-ID ist optional. Modelle werden beim Verbinden geladen.",
    direct:
      "Direkt nutzt nur den primären Schlüssel der Zeile über den lokalen Proxy. Wähle das Modell in Cursor. Auto nutzt den Gruppenstandard.",
    route:
      "Ganze Gruppen der Reihe nach hinzufügen. Auto kann Kontext und Tool-Ergebnisse an andere ausgewählte Anbieter senden.",
    stack:
      "Modelle der Gruppen im Cursor-Menü zusammenführen. Wähle ein Modell manuell. Auto ist aus.",
    replace:
      "Anwenden ersetzt die erweiterte Kanalliste und nutzt nur die gewählten Primärschlüssel.",
    count: "Modelle ({n})",
    sync: "Gruppen abgleichen",
    syncFailed: "Abgleich fehlgeschlagen. Bitte erneut versuchen.",
    quitHint:
      "Arbeit speichern und Cursor innerhalb von zwei Minuten beenden. Cursor startet und verbindet sich dann automatisch.",
    reopen: "Diese Cursor-Instanz vollständig beenden und normal öffnen.",
    advanced: "Erweiterte Einstellungen",
    switch: "Gruppe übernehmen",
    missing: "Die bisherige Gruppe ist nicht verfügbar. Bitte neu wählen.",
    empty: "CloudRelay-Gruppen abgleichen oder einen Anbieter hinzufügen.",
    pending: "Erweiterte Änderungen zuerst speichern oder verwerfen.",
  },
  ja: {
    connect: "接続して Cursor を起動",
    stop: "切断",
    selected: "選択中",
    picker:
      "Cursor で新規 Agent チャットを開き「CRS · モデル名」か Auto を選んでください。",
    catalog: "Cursor がモデル一覧を要求しました",
    noCatalog:
      "Cursor からモデル一覧の要求が来ていません。エラーが出たら作業を保存して Cursor を完全に終了し、再接続してください。",
    waiting: "最初のリクエスト待ち",
    started: "起動済み",
    last: "直近のリクエスト",
    discover: "モデル ID は省略できます。接続時に一覧を取得します。",
    direct:
      "直接接続はローカルプロキシ経由でこの行のメインキーだけを使います。モデルは Cursor で選び、Auto はグループの既定モデルを使います。",
    route:
      "グループ単位で順に追加します。Auto はこのターンのコンテキストやツールの結果を選択した他のプロバイダーにも送信する場合があります。",
    stack:
      "選択したグループのモデルを Cursor のメニューにまとめます。手動でモデルを選んでください。Auto は無効です。",
    replace:
      "適用すると詳細設定のチャネル一覧を置き換え、選択したメインキーだけを使います。",
    count: "{n} モデル",
    sync: "グループを同期",
    syncFailed: "同期できませんでした。再試行してください。",
    quitHint:
      "作業を保存して 2 分以内に Cursor を完全に終了すると、自動で再起動して接続します。",
    reopen: "この Cursor を完全に終了し、通常どおり開いてください。",
    advanced: "詳細設定",
    switch: "グループを切り替える",
    missing: "以前のグループは利用できません。選び直してください。",
    empty: "CloudRelay グループを同期するか、プロバイダーを追加してください。",
    pending: "先に詳細設定の変更を保存または破棄してください。",
  },
  ko: {
    connect: "연결하고 Cursor 실행",
    stop: "연결 끊기",
    selected: "선택됨",
    picker:
      "Cursor에서 새 Agent 대화를 열고 “CRS · 모델명” 또는 Auto를 선택하세요.",
    catalog: "Cursor에서 모델 목록을 요청했습니다",
    noCatalog:
      "Cursor의 모델 목록 요청이 없습니다. 대화가 실패하면 저장 후 Cursor를 완전히 종료하고 다시 연결하세요.",
    waiting: "첫 요청 대기 중",
    started: "실행 중",
    last: "최근 요청",
    discover: "모델 ID는 선택 사항입니다. 연결할 때 목록을 가져옵니다.",
    direct:
      "직접 연결은 로컬 프록시를 통해 해당 행의 기본 키만 사용합니다. Cursor에서 모델을 선택하세요. Auto는 그룹 기본 모델을 사용합니다.",
    route:
      "그룹 전체를 순서대로 추가합니다. Auto가 현재 요청의 맥락과 도구 결과를 선택한 다른 공급자에게 보낼 수 있습니다.",
    stack:
      "선택한 그룹의 모델을 Cursor 메뉴에 합칩니다. 모델을 직접 선택하세요. Auto는 꺼집니다.",
    replace:
      "적용하면 고급 설정의 채널 목록을 바꾸고 선택한 기본 키만 사용합니다.",
    count: "모델 {n}개",
    sync: "그룹 동기화",
    syncFailed: "동기화에 실패했습니다. 다시 시도하세요.",
    quitHint:
      "작업을 저장한 후 2분 안에 Cursor를 완전히 종료하면 자동으로 다시 열고 연결합니다.",
    reopen: "이번에 실행한 Cursor를 완전히 종료한 후 평소처럼 여세요.",
    advanced: "고급 설정",
    switch: "선택한 그룹으로 전환",
    missing: "이전 그룹을 사용할 수 없습니다. 다시 선택하세요.",
    empty: "CloudRelay 그룹을 동기화하거나 공급자를 추가하세요.",
    pending: "먼저 고급 설정의 변경 사항을 저장하거나 취소하세요.",
  },
  ru: {
    connect: "Подключить и запустить Cursor",
    stop: "Отключить",
    selected: "Выбрано",
    picker:
      "Создайте новый чат Agent в Cursor и выберите «CRS · модель» или Auto.",
    catalog: "Cursor запросил модели",
    noCatalog:
      "Cursor ещё не запрашивал список моделей. При ошибке сохраните работу, полностью закройте Cursor и подключитесь снова.",
    waiting: "Ожидание первого запроса",
    started: "Запущено",
    last: "Последний запрос",
    discover:
      "ID модели можно не указывать. Список загрузится при подключении.",
    direct:
      "Прямое подключение использует основной ключ строки через локальный прокси. Выберите модель в Cursor. Auto использует модель группы по умолчанию.",
    route:
      "Добавляйте группы по порядку. Auto может передать контекст и результаты инструментов другим выбранным поставщикам.",
    stack:
      "Модели выбранных групп появятся в меню Cursor. Выбирайте модель вручную. Auto выключен.",
    replace:
      "Применение заменяет список каналов в расширенных настройках и использует только выбранные основные ключи.",
    count: "Модели ({n})",
    sync: "Обновить группы",
    syncFailed: "Сбой синхронизации. Повторите позже.",
    quitHint:
      "Сохраните работу и полностью закройте Cursor в течение двух минут. Он откроется и подключится автоматически.",
    reopen:
      "Полностью закройте этот экземпляр Cursor и откройте его как обычно.",
    advanced: "Расширенные настройки",
    switch: "Применить группу",
    missing: "Предыдущая группа недоступна. Выберите другую.",
    empty: "Синхронизируйте группы CloudRelay или добавьте провайдера.",
    pending: "Сохраните или отмените изменения расширенных настроек.",
  },
  tr: {
    connect: "Bağlan ve Cursor’ı başlat",
    stop: "Bağlantıyı kes",
    selected: "Seçildi",
    picker:
      "Cursor’da yeni bir Agent sohbeti açıp “CRS · model adı” veya Auto seçin.",
    catalog: "Cursor model listesini istedi",
    noCatalog:
      "Cursor henüz model listesini istemedi. Hata olursa çalışmanızı kaydedin, Cursor’u kapatın ve yeniden bağlanın.",
    waiting: "İlk istek bekleniyor",
    started: "Çalışıyor",
    last: "Son istek",
    discover:
      "Model kimliği isteğe bağlıdır. Modeller bağlantı sırasında yüklenir.",
    direct:
      "Doğrudan bağlantı yerel proxy üzerinden yalnızca bu satırın birincil anahtarını kullanır. Modeli Cursor’da seçin. Auto grubun varsayılanını kullanır.",
    route:
      "Grupları sırayla ekleyin. Auto bu turun bağlamını ve araç sonuçlarını seçili diğer sağlayıcılara gönderebilir.",
    stack:
      "Seçilen grupların modelleri Cursor menüsünde birleşir. Modeli elle seçin. Auto kapalıdır.",
    replace:
      "Uygulamak gelişmiş ayarlardaki kanal listesini değiştirir ve yalnızca seçili birincil anahtarları kullanır.",
    count: "Model sayısı {n}",
    sync: "Grupları eşitle",
    syncFailed: "Eşitleme başarısız. Tekrar deneyin.",
    quitHint:
      "Çalışmanızı kaydedip Cursor’ı iki dakika içinde tamamen kapatın. Otomatik olarak yeniden açılıp bağlanacak.",
    reopen: "Bu Cursor örneğini tamamen kapatıp normal şekilde açın.",
    advanced: "Gelişmiş ayarlar",
    switch: "Seçilen gruba geç",
    missing: "Önceki grup kullanılamıyor. Yeniden seçin.",
    empty: "CloudRelay gruplarını eşitleyin veya sağlayıcı ekleyin.",
    pending: "Önce gelişmiş ayar değişikliklerini kaydedin veya iptal edin.",
  },
};

export function useCursorConnectText() {
  const { i18n } = useTranslation();
  const language = languageFromLocale(
    i18n?.resolvedLanguage ?? i18n?.language ?? "en",
  );
  return messages[language];
}
