import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import {
  DatabaseUpgrade,
  type StartupErrorPayload,
} from "./components/DatabaseUpgrade";
import "./index.css";
// 导入国际化配置
import i18n, { i18nReady, syncLanguageFromSettings } from "./i18n";
import { QueryClientProvider } from "@tanstack/react-query";
import { ThemeProvider } from "@/components/theme-provider";
import { TooltipProvider } from "@/components/ui/tooltip";
import { MotionConfig } from "framer-motion";
import { queryClient } from "@/lib/query/queryClient";
import { settingsApi } from "@/lib/api/settings";
import { Toaster } from "@/components/ui/sonner";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import { message } from "@tauri-apps/plugin-dialog";
import { exit } from "@tauri-apps/plugin-process";
import { FrontendErrorBoundary } from "./components/FrontendErrorBoundary";
import {
  installGlobalErrorHandlers,
  reportFrontendError,
} from "./lib/frontendLogger";
import {
  MODELS_DEV_SYNC_CONFIG_QUERY_KEY,
  syncModelsDevPricingOnStartup,
} from "./lib/modelsDevAutoSync";
import { notifyModelsDevSyncFailed } from "@/lib/backgroundTaskNotice";
import { initializeWindowActivity } from "@/lib/windowActivity";
import { initializeInputModality } from "@/lib/inputModality";
import { initializeInterfacePrefs } from "@/lib/interfacePrefs";
import { disableContextMenu } from "@/lib/disableContextMenu";
import { authorContactHint } from "@/lib/crSwitch";

installGlobalErrorHandlers();
disableContextMenu();

// 根据平台添加 body class，便于平台特定样式
try {
  const ua = navigator.userAgent || "";
  const plat = (navigator.platform || "").toLowerCase();
  const isMac = /mac/i.test(ua) || plat.includes("mac");
  if (isMac) {
    document.body.classList.add("is-mac");
  }
} catch {
  // 忽略平台检测失败
}

/**
 * 处理配置加载失败：显示错误消息并强制退出应用
 * 不给用户"取消"选项，因为配置损坏时应用无法正常运行
 */
async function handleConfigLoadError(
  payload: StartupErrorPayload | null,
): Promise<void> {
  const path = payload?.path ?? "~/.cr-switch/config.json";
  const detail = payload?.error ?? "Unknown error";
  const explanation = i18n.t("errors.configLoadFailedMessage", {
    path,
    detail,
    defaultValue:
      "无法读取配置文件：\n{{path}}\n\n错误详情：\n{{detail}}\n\n请手动检查 JSON 是否有效，或从同目录的备份文件（如 config.json.bak）恢复。\n\n应用将退出以便您进行修复。",
  });

  await message(`${explanation}\n\n${authorContactHint(i18n.t)}`, {
    title: i18n.t("errors.configLoadFailedTitle", {
      defaultValue: "配置加载失败",
    }),
    kind: "error",
  });

  await exit(1);
}

// 监听后端的配置加载错误事件：仅提醒用户并强制退出，不修改任何配置文件
try {
  void listen("configLoadError", async (evt) => {
    await handleConfigLoadError(evt.payload as StartupErrorPayload | null);
  });
} catch (e) {
  // 忽略事件订阅异常（例如在非 Tauri 环境下）
  reportFrontendError("config_load_error_listener", e);
}

async function bootstrap() {
  // 界面密度和缩放要在任何界面渲染之前用上（含下面的数据库升级界面），首屏不会先按紧凑尺寸画一遍
  initializeInterfacePrefs();

  // 等待当前语言的按需语言包加载完成（与下方初始化错误查询并行），首帧即显示正确文案
  const initErrorPromise = invoke<StartupErrorPayload | null>(
    "get_init_error",
  ).catch((e) => {
    reportFrontendError("get_init_error", e);
    return null;
  });
  await i18nReady.catch((e) => reportFrontendError("i18n_init", e));

  let databaseWarning: StartupErrorPayload | undefined;
  // 启动早期主动查询后端初始化状态，避免事件竞态
  try {
    const initError = await initErrorPromise;
    if (
      initError &&
      (initError.kind === "database_recovery" ||
        initError.kind === "db_version_too_new")
    ) {
      // Database recovery runs before the normal AppState is available.
      ReactDOM.createRoot(document.getElementById("root")!).render(
        <React.StrictMode>
          <FrontendErrorBoundary>
            <ThemeProvider defaultTheme="system" storageKey="cc-switch-theme">
              <DatabaseUpgrade payload={initError} />
              <Toaster />
            </ThemeProvider>
          </FrontendErrorBoundary>
        </React.StrictMode>,
      );
      return;
    }
    if (initError?.kind === "database_warning") {
      databaseWarning = initError;
    } else if (initError && (initError.path || initError.error)) {
      await handleConfigLoadError(initError);
      // 注意：不会执行到这里，因为 exit(1) 会终止进程
      return;
    }
  } catch (e) {
    // 忽略拉取错误，继续渲染
    reportFrontendError("get_init_error", e);
  }

  initializeWindowActivity();
  initializeInputModality();

  // 首屏语言来自 localStorage 缓存；拿到后端保存的语言后再校正一次。
  // 与 useSettingsQuery 共用 ["settings"] 缓存，进设置页不会重复拉取。
  void queryClient
    .fetchQuery({ queryKey: ["settings"], queryFn: () => settingsApi.get() })
    .then((settings) => syncLanguageFromSettings(settings.language))
    .catch((error) => reportFrontendError("startup_language_sync", error));

  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <FrontendErrorBoundary>
        <QueryClientProvider client={queryClient}>
          <ThemeProvider defaultTheme="system" storageKey="cc-switch-theme">
            {/* 系统开了「减少动态效果」时，framer-motion 的位移动画一律跳过 */}
            <MotionConfig reducedMotion="user">
              {/* 全局悬停提示：移上去立即出现（HoverTip） */}
              <TooltipProvider delayDuration={0} skipDelayDuration={0}>
                <App databaseWarning={databaseWarning} />
              </TooltipProvider>
            </MotionConfig>
            <Toaster />
          </ThemeProvider>
        </QueryClientProvider>
      </FrontendErrorBoundary>
    </React.StrictMode>,
  );

  void syncModelsDevPricingOnStartup()
    .then((result) => {
      if (!result.skipped) {
        return Promise.all([
          queryClient.invalidateQueries({ queryKey: ["usage"] }),
          queryClient.invalidateQueries({
            queryKey: MODELS_DEV_SYNC_CONFIG_QUERY_KEY,
          }),
        ]);
      }
    })
    .catch((error) => {
      // 离线或 models.dev 暂时不可用不应阻塞应用启动，但要说清楚是哪个请求失败了。
      reportFrontendError("models_dev_startup_sync", error);
      notifyModelsDevSyncFailed(error);
      void queryClient.invalidateQueries({
        queryKey: MODELS_DEV_SYNC_CONFIG_QUERY_KEY,
      });
    });
}

void bootstrap();
