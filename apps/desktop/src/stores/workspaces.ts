import { create } from "zustand";
import type {
  CreateProjectInput,
  DiffStat,
  Project,
  Workspace,
} from "../lib/protocol";
import {
  archiveWorkspace,
  createProject,
  createWorkspace,
  listProjects,
  listWorkspaces,
  workspaceDiffStat,
} from "../lib/client";

interface WorkspacesStore {
  projects: Project[];
  workspacesByProject: Record<number, Workspace[]>;
  diffStats: Record<number, DiffStat>;
  selectedWorkspaceId: number | null;
  loadProjects: () => Promise<void>;
  loadWorkspaces: (projectId: number) => Promise<void>;
  addProject: (input: CreateProjectInput) => Promise<Project>;
  addWorkspace: (projectId: number, name: string) => Promise<Workspace>;
  archive: (workspaceId: number) => Promise<void>;
  select: (workspaceId: number) => void;
  refreshDiffStat: (workspaceId: number) => Promise<void>;
}

export const useWorkspaces = create<WorkspacesStore>((set, get) => ({
  projects: [],
  workspacesByProject: {},
  diffStats: {},
  selectedWorkspaceId: null,
  loadProjects: async (): Promise<void> => {
    const projects = await listProjects();
    set({ projects });
    await Promise.all(projects.map((p) => get().loadWorkspaces(p.id)));
  },
  loadWorkspaces: async (projectId): Promise<void> => {
    const workspaces = await listWorkspaces(projectId);
    set((prev) => ({
      workspacesByProject: {
        ...prev.workspacesByProject,
        [projectId]: workspaces,
      },
    }));
  },
  addProject: async (input): Promise<Project> => {
    const project = await createProject(input);
    set((prev) => ({ projects: [...prev.projects, project] }));
    return project;
  },
  addWorkspace: async (projectId, name): Promise<Workspace> => {
    const workspace = await createWorkspace(projectId, name);
    set((prev) => ({
      workspacesByProject: {
        ...prev.workspacesByProject,
        [projectId]: [
          ...(prev.workspacesByProject[projectId] ?? []),
          workspace,
        ],
      },
    }));
    get().select(workspace.id);
    return workspace;
  },
  archive: async (workspaceId): Promise<void> => {
    await archiveWorkspace(workspaceId);
    set((prev) => {
      const workspacesByProject: Record<number, Workspace[]> = {};
      for (const [pid, list] of Object.entries(prev.workspacesByProject)) {
        workspacesByProject[Number(pid)] = list.map((w) =>
          w.id === workspaceId ? { ...w, status: "archived" } : w,
        );
      }
      return {
        workspacesByProject,
        selectedWorkspaceId:
          prev.selectedWorkspaceId === workspaceId
            ? null
            : prev.selectedWorkspaceId,
      };
    });
  },
  select: (workspaceId): void => {
    set({ selectedWorkspaceId: workspaceId });
    void get().refreshDiffStat(workspaceId);
  },
  refreshDiffStat: async (workspaceId): Promise<void> => {
    const stat = await workspaceDiffStat(workspaceId);
    set((prev) => ({
      diffStats: { ...prev.diffStats, [workspaceId]: stat },
    }));
  },
}));
