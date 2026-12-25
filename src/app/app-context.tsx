import { createContext, useContext } from "react";
import type { useLibraryOrganization } from "../library-organization";
import type { useSessionRecovery } from "../session-recovery-provider";
import type { Workspace, WorkspaceState } from "./workspace";

export type Theme = "light" | "dark" | "oled";
export interface AppValue {
  state: WorkspaceState;
  store: Workspace;
  library: ReturnType<typeof useLibraryOrganization>;
  recovery: ReturnType<typeof useSessionRecovery>;
  theme: Theme;
  setTheme: (theme: Theme) => void;
  mac: boolean;
  openImport: () => void;
}
export const AppContext = createContext<AppValue | null>(null);
export function useApp(): AppValue {
  const value = useContext(AppContext);
  if (!value) throw new Error("This part needs the app around it");
  return value;
}
