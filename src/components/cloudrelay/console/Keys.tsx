import {
  cloneElement,
  type FormEvent,
  type ReactElement,
  useRef,
  useState,
} from "react";
import { APP_DISPLAY_NAME } from "@/components/shell/AppGlyph";
import { Pencil, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import type { CloudRelayKey } from "@/lib/api/cloudrelay";
import {
  consoleRequest,
  type ConsoleProps,
  useConsoleQuery,
  useCopy,
} from "@/lib/api/relayConsole";
import type { AppId } from "@/lib/api/types";
import { toast } from "@/lib/toast";
import { CreateGroupFields } from "./KeysGroups";
import { changedLimits, type KeyAmounts, KeyLimits } from "./KeysLimits";

interface KeyDetail extends KeyAmounts {
  id: number | string;
  name: string;
  expires_at: string | null;
  status: "active" | "inactive" | "expired" | "quota_exhausted";
}

type KeyChanges = NonNullable<ReturnType<typeof changedLimits>> & {
  name?: string;
  status?: "active" | "inactive";
  expires_at?: string;
};

type KeyProps = ConsoleProps & { trigger?: ReactElement };
type KeyCreateProps = KeyProps & {
  forApp?: AppId;
  initialGroupId?: string;
  onCreated?: (id: string, app: AppId) => void;
};
type KeyEditProps = KeyProps & { item: CloudRelayKey; scopeApp?: AppId };
type KeyDialogProps = KeyCreateProps & Partial<KeyEditProps>;

export function KeyCreate(props: KeyCreateProps) {
  return <KeyDialog key={props.status.account.id} {...props} />;
}

export function KeyEdit(props: KeyEditProps) {
  return (
    <KeyDialog key={`${props.status.account.id}:${props.item.id}`} {...props} />
  );
}

function KeyDialog(props: KeyDialogProps) {
  const c = useCopy();
  const { item, trigger } = props;
  const [open, setOpen] = useState(false);
  const [pending, setPending] = useState(false);
  const close = () => setOpen(false);
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!pending) setOpen(next);
      }}
    >
      <DialogTrigger asChild>
        {trigger ? (
          cloneElement(trigger, {
            type: "button",
            ...(!item && props.status.syncing && { disabled: true }),
          })
        ) : item ? (
          <Button
            type="button"
            variant="neutral"
            size="compact"
            aria-label={`${c("编辑 Key", "Edit Key")} ${item.name}`}
          >
            <Pencil className="size-3.5" aria-hidden="true" />
            {c("编辑", "Edit")}
          </Button>
        ) : (
          <Button
            type="button"
            disabled={props.status.syncing}
            variant={props.forApp ? "solid" : "neutral"}
            size={props.forApp ? "regular" : "compact"}
          >
            <Plus className="size-4" aria-hidden="true" />
            {props.forApp
              ? c("使用 CloudRelay", "Use CloudRelay")
              : c("创建 Key", "Create Key")}
          </Button>
        )}
      </DialogTrigger>
      {open && (
        <DialogContent
          data-unsaved-ignore
          zIndex={props.scopeApp || props.forApp ? "top" : "base"}
          className="w-[calc(100%-2rem)] max-w-[30rem]"
        >
          <DialogHeader>
            <DialogTitle>
              {item
                ? c("编辑 Key", "Edit Key")
                : props.forApp
                  ? c(
                      `连接 ${APP_DISPLAY_NAME[props.forApp]}`,
                      `Connect ${APP_DISPLAY_NAME[props.forApp]}`,
                    )
                  : c("创建 Key", "Create Key")}
            </DialogTitle>
            <DialogDescription className="break-words">
              {item
                ? [item.name, item.groupName].filter(Boolean).join(" · ")
                : props.forApp
                  ? c(
                      "将为此应用创建专用密钥。新建后由你确认是否启用。",
                      "Create a dedicated key, then confirm whether to activate it.",
                    )
                  : c(
                      "按客户端推荐分组。创建后可选择是否在本机启用。",
                      "Choose a group for your client. You can activate the Key locally after creation.",
                    )}
            </DialogDescription>
          </DialogHeader>
          {item ? (
            <EditDetails
              {...props}
              item={item}
              close={close}
              pending={pending}
              setPending={setPending}
            />
          ) : (
            <KeyForm
              {...props}
              close={close}
              pending={pending}
              setPending={setPending}
            />
          )}
        </DialogContent>
      )}
    </Dialog>
  );
}

type FormProps = KeyDialogProps & {
  pending: boolean;
  setPending: (pending: boolean) => void;
  close: () => void;
};

function EditDetails(props: FormProps & { item: CloudRelayKey }) {
  const c = useCopy();
  const { status, item, close } = props;
  const detail = useConsoleQuery<KeyDetail>(status, `/keys/${item.id}`);
  if (detail.data && String(detail.data.id) === item.id)
    return <KeyForm {...props} detail={detail.data} />;
  return (
    <>
      {detail.isPending ? (
        <p role="status" className="px-6 py-2 text-body text-fg-2">
          {c("加载中…", "Loading…")}
        </p>
      ) : (
        <p role="alert" className="px-6 py-2 text-body text-danger-text">
          {c(
            "无法读取 Key 详情，请重试。",
            "Could not load Key details. Try again.",
          )}
        </p>
      )}
      <DialogFooter>
        <Button type="button" variant="neutral" onClick={close}>
          {c("取消", "Cancel")}
        </Button>
        {!detail.isPending && (
          <Button
            type="button"
            disabled={detail.isFetching}
            onClick={() => void detail.refetch()}
          >
            {c("重试", "Retry")}
          </Button>
        )}
      </DialogFooter>
    </>
  );
}

function localDateTime(value?: string | null) {
  if (!value) return "";
  const date = new Date(value);
  if (!Number.isFinite(date.getTime())) return "";
  return new Date(date.getTime() - date.getTimezoneOffset() * 60000)
    .toISOString()
    .slice(0, 16);
}

function KeyChangeSummary({ changes }: { changes: KeyChanges }) {
  const c = useCopy();
  const limit = (label: string, value?: number) =>
    value !== undefined && (
      <li>
        {label} {value === 0 ? c("不限额", "Unlimited") : `$${value}`}
      </li>
    );
  return (
    <ul className="mt-3 grid grid-cols-1 gap-1 break-words text-body tabular-nums text-fg-1">
      {changes.status === "inactive" && (
        <li className="text-danger-text">
          {c(
            "停用后，所有配置都将无法使用这把密钥。",
            "Disabling this key stops every configuration from using it.",
          )}
        </li>
      )}
      {changes.status === "active" && (
        <li>{c("在站点启用这把密钥", "Enable this key on the site")}</li>
      )}
      {changes.name && (
        <li>{c(`改名为「${changes.name}」`, `Rename to “${changes.name}”`)}</li>
      )}
      {limit(c("额度上限", "Quota"), changes.quota)}
      {limit(c("5 小时上限", "5-hour limit"), changes.rate_limit_5h)}
      {limit(c("1 天上限", "1-day limit"), changes.rate_limit_1d)}
      {limit(c("7 天上限", "7-day limit"), changes.rate_limit_7d)}
      {changes.expires_at !== undefined && (
        <li>
          {changes.expires_at
            ? `${c("到期时间（本地）", "Expires at (local time)")} ${new Date(changes.expires_at).toLocaleString()}`
            : c("清除到期时间，永久有效", "Remove the expiry date")}
        </li>
      )}
    </ul>
  );
}

function KeyForm({
  status,
  item,
  scopeApp,
  refresh,
  onCreated,
  forApp,
  initialGroupId,
  close,
  pending,
  setPending,
  detail,
}: FormProps & { detail?: KeyDetail }) {
  const c = useCopy();
  // Freeze the original fields while editing, including expiry seconds omitted by datetime-local.
  const [initial] = useState(detail);
  // Expired and quota-exhausted Keys are re-evaluated by the server only
  // when their corresponding restriction changes. Never coerce them to inactive.
  const canToggle =
    initial?.status === "active" || initial?.status === "inactive";
  const [enabled, setEnabled] = useState(initial?.status === "active");
  const touched = useRef(new Set<string>());
  const [error, setError] = useState("");
  const [saved, setSaved] = useState<{ id: string; app?: AppId }>();
  const [review, setReview] = useState<KeyChanges>();
  const saveButton = useRef<HTMLButtonElement>(null);
  const backButton = useRef<HTMLButtonElement>(null);
  const busy = useRef(false);
  const expiry = localDateTime(initial?.expires_at);
  const apps = item?.usedByApps && [...new Set(item.usedByApps)];
  const needsReview =
    !apps ||
    apps.length > 1 ||
    (scopeApp !== undefined && apps.some((app) => app !== scopeApp));
  const scope = item && (
    <>
      <span className="block text-fg-1">
        {c(
          "所有使用这把密钥的配置都会生效。",
          "Changes apply to every configuration that uses this key.",
        )}
      </span>
      {!apps
        ? c("本机使用范围未知。", "Local usage is unknown.")
        : apps.length
          ? c("本机应用：", "Local apps: ") +
            apps.map((app) => APP_DISPLAY_NAME[app] ?? app).join(c("、", ", "))
          : c("本机暂无应用使用。", "No local apps use this key.")}
    </>
  );

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    event.stopPropagation();
    if (busy.current || review) return;
    if (saved) return void save();
    setError("");
    const data = new FormData(event.currentTarget);
    // Browsers normalize number and datetime inputs. Preserve every field the
    // user left alone, including the original expiry seconds and name spacing.
    if (initial) {
      for (const field of Array.from(data.keys())) {
        if (!touched.current.has(field)) data.delete(field);
      }
    }
    const name = String(data.get("name") ?? "").trim();
    const limits = changedLimits(data, initial);
    const expires = String(data.get("expires") ?? "");
    if ((!initial || data.has("name")) && !name)
      return setError(c("请输入 Key 名称。", "Enter a Key name."));
    if (!limits)
      return setError(c("额度不能为负数。", "Enter a non-negative quota."));
    if (item && initial) {
      const changes: KeyChanges = { ...limits };
      if (data.has("name") && name !== initial.name.trim()) changes.name = name;
      if (canToggle && enabled !== (initial.status === "active"))
        changes.status = enabled ? "active" : "inactive";
      if (data.has("expires") && expires !== expiry) {
        if (expires && !Number.isFinite(Date.parse(expires)))
          return setError(c("请输入有效的到期时间。", "Enter a valid expiry."));
        changes.expires_at = expires ? new Date(expires).toISOString() : "";
      }
      if (!Object.keys(changes).length) return close();
      // Only the explicit confirmation may send this exact patch.
      if (needsReview) return setReview(changes);
      return void save(changes);
    }
    const groupId = Number(data.get("group_id"));
    if (!Number.isSafeInteger(groupId) || groupId <= 0)
      return setError(c("请选择可用分组。", "Choose an available group."));
    const days = Number(expires);
    if (expires && (!Number.isSafeInteger(days) || days <= 0))
      return setError(
        c("有效天数必须为正整数。", "Enter a positive whole number of days."),
      );
    void save(
      {
        name,
        group_id: groupId,
        ...limits,
        ...(days && { expires_in_days: days }),
      },
      data.get("app") as AppId,
    );
  }

  async function save(body?: object, app?: AppId) {
    if (busy.current) return;
    let result = saved;
    busy.current = true;
    setReview(undefined);
    setPending(true);
    setError("");
    try {
      // A failed local sync must never replay a successful PUT or POST.
      if (!result) {
        if (!body) return;
        if (item) {
          await consoleRequest(status, "PUT", `/keys/${item.id}`, body);
          result = { id: item.id };
        } else {
          const created = await consoleRequest<Pick<KeyDetail, "id">>(
            status,
            "POST",
            "/keys",
            body,
          );
          result = { id: String(created.id), app };
        }
        setSaved(result);
      }
      await refresh();
    } catch {
      setError(
        result
          ? c(
              "站点已保存，本机同步失败。请重试同步。",
              "Saved on the site. Retry local sync.",
            )
          : c(
              "保存失败。请检查网络和 Key 设置后重试。",
              "Could not save. Check your connection and Key settings.",
            ),
      );
      return;
    } finally {
      busy.current = false;
      setPending(false);
    }
    close();
    toast.success(
      item ? c("Key 已更新", "Key updated") : c("Key 已创建", "Key created"),
    );
    if (result.app) onCreated?.(result.id, result.app);
  }

  const advanced = (
    <>
      <label className="grid min-w-0 gap-1">
        {c("Key 名称", "Key name")}
        <Input
          name="name"
          required
          maxLength={100}
          placeholder={c("例如：工作电脑", "e.g. Work laptop")}
          defaultValue={
            initial?.name ?? (forApp ? APP_DISPLAY_NAME[forApp] : undefined)
          }
        />
      </label>
      <KeyLimits initial={initial} />
      <label className="grid min-w-0 gap-1">
        {item
          ? c("到期时间（本地）", "Expires at (local time)")
          : c("有效天数", "Valid for (days)")}
        {item ? (
          <Input
            name="expires"
            type="datetime-local"
            className="min-w-0"
            defaultValue={expiry}
          />
        ) : (
          <Input
            name="expires"
            type="number"
            min={1}
            step={1}
            placeholder={c("留空永久有效", "Blank for no expiry")}
          />
        )}
        {item && (
          <span className="text-caption text-fg-2">
            {c("清空后永久有效", "Clear for no expiry")}
          </span>
        )}
      </label>
    </>
  );
  return (
    <form
      onSubmit={submit}
      onChange={(event) => {
        if (event.target instanceof HTMLInputElement)
          touched.current.add(event.target.name);
      }}
      className="flex min-h-0 flex-auto flex-col text-body"
    >
      {/* Keep native Enter submission in the editor, never in the review. */}
      <input type="submit" hidden disabled={pending || !!review} />
      <div className="min-h-0 overflow-y-auto px-6 py-1">
        {scope && <p className="mb-3 text-caption text-fg-2">{scope}</p>}
        <fieldset className="grid min-w-0 gap-3" disabled={pending || !!saved}>
          {!item && (
            <CreateGroupFields
              status={status}
              forApp={forApp}
              initialGroupId={initialGroupId}
            />
          )}
          {forApp ? (
            <details className="text-body">
              <summary className="cursor-pointer text-fg-2">
                {c(
                  "自定义名称、额度和有效期",
                  "Customize name, budget and expiry",
                )}
              </summary>
              <div className="mt-3 grid gap-3">{advanced}</div>
            </details>
          ) : (
            advanced
          )}
          {initial && (
            <div className="flex flex-wrap items-center justify-between gap-2 py-1">
              {canToggle && (
                <>
                  <span>{c("站点启用", "Enabled on site")}</span>
                  <Switch
                    type="button"
                    checked={enabled}
                    onCheckedChange={setEnabled}
                    aria-label={c("站点启用", "Enabled on site")}
                  />
                </>
              )}
              {(initial.status === "expired" ||
                initial.status === "quota_exhausted") && (
                <p className="w-full text-caption text-warning-text">
                  {initial.status === "expired"
                    ? c(
                        "Key 已到期。将到期时间延至未来或清空后，站点会自动恢复。",
                        "Expired. Extending or clearing the expiry reactivates this Key.",
                      )
                    : c(
                        "总额度已用尽。将总额度调至高于已用金额或清空后，站点会自动恢复。",
                        "Quota exhausted. Raising or removing the limit restores this Key.",
                      )}
                </p>
              )}
            </div>
          )}
        </fieldset>
        {error && (
          <p role="alert" className="pt-2 text-caption text-danger-text">
            {error}
          </p>
        )}
      </div>
      <DialogFooter>
        <Button
          type="button"
          variant="neutral"
          disabled={pending}
          onClick={close}
        >
          {saved ? c("关闭", "Close") : c("取消", "Cancel")}
        </Button>
        <Button
          ref={saveButton}
          type="button"
          disabled={pending}
          onClick={(event) => event.currentTarget.form?.requestSubmit()}
        >
          {pending
            ? c("正在保存…", "Saving…")
            : saved
              ? c("重试同步", "Retry sync")
              : item
                ? c("保存", "Save")
                : c("创建", "Create")}
        </Button>
      </DialogFooter>
      {item && review && (
        <Dialog open onOpenChange={(next) => !next && setReview(undefined)}>
          <DialogContent
            role="alertdialog"
            zIndex="top"
            className="w-[calc(100%-2rem)] max-w-sm"
            onOpenAutoFocus={(event) => {
              event.preventDefault();
              backButton.current?.focus();
            }}
            onCloseAutoFocus={(event) => {
              event.preventDefault();
              saveButton.current?.focus();
            }}
          >
            <div className="min-h-0 overflow-y-auto">
              <DialogHeader>
                <DialogTitle className="break-words">
                  {c(`确认修改「${item.name}」？`, `Update “${item.name}”?`)}
                </DialogTitle>
                <DialogDescription asChild>
                  <div>
                    {scope}
                    <KeyChangeSummary changes={review} />
                  </div>
                </DialogDescription>
              </DialogHeader>
            </div>
            <DialogFooter>
              <Button
                ref={backButton}
                type="button"
                variant="neutral"
                onClick={() => setReview(undefined)}
              >
                {c("返回编辑", "Back to editing")}
              </Button>
              <Button
                type="button"
                variant={review.status === "inactive" ? "destructive" : "solid"}
                onClick={() => void save(review)}
              >
                {c("确认保存", "Confirm save")}
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </form>
  );
}
