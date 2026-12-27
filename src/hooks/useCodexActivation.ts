import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { BeginCodexChange } from "@/utils/codexKeyActivation";

export function useCodexActivation(active: boolean, directory = "") {
  const sequence = useRef(0);
  const accepted = useRef(0);
  // 同一目录离开再回来也算新的一次访问。异步准备可能在离开后才调用 begin。
  const visit = useMemo(() => ({ active, directory }), [active, directory]);
  const currentVisit = useRef<typeof visit | null>(null);
  const [pending, setPending] = useState<{
    visit: typeof visit;
    id: number;
  } | null>(null);
  useLayoutEffect(() => {
    currentVisit.current = visit;
    return () => {
      currentVisit.current = null;
    };
  }, [visit]);
  const beginCodexChange = useCallback<BeginCodexChange>(() => {
    const id = ++sequence.current;
    return (prompt) => {
      if (
        !visit.active ||
        currentVisit.current !== visit ||
        id <= accepted.current
      )
        return;
      accepted.current = id;
      setPending(prompt ? { visit, id } : null);
    };
  }, [visit]);
  const finish = useCallback((id: number) => {
    setPending((current) => (current?.id === id ? null : current));
  }, []);
  const request = pending?.visit === visit ? pending.id : 0;
  return { request, beginCodexChange, finish };
}
