import { Fragment, useEffect, useRef, useState, type ReactNode } from "react";
import { Ellipsis, type LucideIcon } from "lucide-react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useCopy } from "@/lib/api/relayConsole";

export interface MenuAction {
  label: string;
  icon: LucideIcon;
  run: () => void;
  disabled?: boolean;
  separate?: boolean;
}

interface Props {
  label: string;
  actions: (MenuAction | false | undefined)[];
  children: ReactNode;
  header?: boolean;
  disabled?: boolean;
}

export function RouteMenu({
  label,
  actions,
  children,
  header,
  disabled,
}: Props) {
  const c = useCopy();
  // A mouse invocation anchors the menu to the pointer. Keyboard and touch
  // users can open the same menu from the separate More button.
  const [anchor, setAnchor] = useState<"button" | { x: number; y: number }>();
  useEffect(() => {
    if (disabled) setAnchor(undefined);
  }, [disabled]);
  const open = !!anchor && !disabled;
  const pointer = typeof anchor === "object" && open ? anchor : undefined;
  const keyboardTarget = useRef<HTMLButtonElement | null>(null);
  const description = c("更多操作", "More actions") + " · " + label;
  return (
    <div
      className={
        header ? "conn-action-host conn-header-actions" : "conn-action-host"
      }
      data-open={open || undefined}
      onContextMenu={(event) => {
        const node = event.currentTarget;
        if (!node.contains(event.target as Node)) return;
        event.preventDefault();
        event.stopPropagation();
        if (disabled) return;
        const rect = node.getBoundingClientRect();
        const keyboard = !event.clientX && !event.clientY;
        keyboardTarget.current = keyboard
          ? (event.target as Element).closest("button")
          : null;
        setAnchor(
          keyboard
            ? "button"
            : {
                x: event.clientX - rect.left,
                y: event.clientY - rect.top,
              },
        );
      }}
      onKeyDown={(event) => {
        if (disabled || !event.currentTarget.contains(event.target as Node))
          return;
        if (
          event.key === "ContextMenu" ||
          (event.shiftKey && event.key === "F10")
        ) {
          event.preventDefault();
          event.stopPropagation();
          keyboardTarget.current = (event.target as Element).closest("button");
          setAnchor("button");
        }
      }}
    >
      {children}
      <DropdownMenu
        modal={false}
        open={open}
        onOpenChange={(next) => {
          if (next) keyboardTarget.current = null;
          setAnchor(next ? "button" : undefined);
        }}
      >
        <DropdownMenuTrigger
          className="conn-more"
          disabled={disabled}
          aria-label={description}
          title={description}
          style={
            pointer
              ? {
                  left: pointer.x,
                  top: pointer.y,
                  width: 1,
                  height: 1,
                  opacity: 0,
                  pointerEvents: "none",
                }
              : undefined
          }
        >
          <Ellipsis size={17} />
        </DropdownMenuTrigger>
        <DropdownMenuContent
          className="conn-popup"
          aria-label={description}
          align={pointer ? "start" : "end"}
          sideOffset={pointer ? 0 : 4}
          collisionPadding={8}
          onInteractOutside={() => {
            keyboardTarget.current = null;
          }}
          onCloseAutoFocus={(event) => {
            const target = keyboardTarget.current;
            keyboardTarget.current = null;
            if (document.activeElement?.closest('[role="dialog"]')) {
              event.preventDefault();
            } else if (target?.isConnected) {
              event.preventDefault();
              target.focus({ preventScroll: true });
            }
          }}
        >
          <DropdownMenuLabel className="conn-menu-title" title={label}>
            {label}
          </DropdownMenuLabel>
          <DropdownMenuSeparator />
          {actions.map(
            (action) =>
              action && (
                <Fragment key={action.label}>
                  {action.separate && <DropdownMenuSeparator />}
                  <DropdownMenuItem
                    disabled={action.disabled}
                    onSelect={action.run}
                  >
                    <action.icon
                      size={16}
                      strokeWidth={1.8}
                      aria-hidden="true"
                    />
                    <span>{action.label}</span>
                  </DropdownMenuItem>
                </Fragment>
              ),
          )}
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}
