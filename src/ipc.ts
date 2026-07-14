import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import {
  listen as tauriListen,
  type EventCallback,
  type UnlistenFn,
} from "@tauri-apps/api/event";

type CommandArgs = Record<string, unknown> | undefined;
type ViteImportMeta = ImportMeta & { readonly env: { readonly DEV: boolean } };

function shouldUseBrowserMock(): boolean {
  return (import.meta as ViteImportMeta).env.DEV && !("__TAURI_INTERNALS__" in window);
}

export async function invoke<T>(command: string, args?: CommandArgs): Promise<T> {
  if (shouldUseBrowserMock()) {
    const mock = await import("./ipc.mock");
    return mock.invoke<T>(command, args);
  }

  return tauriInvoke<T>(command, args);
}

export async function listen<T>(
  event: string,
  callback: EventCallback<T>,
): Promise<UnlistenFn> {
  if (shouldUseBrowserMock()) {
    const mock = await import("./ipc.mock");
    return mock.listen(event, callback);
  }

  return tauriListen(event, callback);
}
