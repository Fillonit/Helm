import { useState, type FormEvent } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FolderOpen } from "lucide-react";
import { Button } from "./ui/Button";
import { Spinner } from "./ui/Spinner";
import { Dialog, TextField } from "./ui/Dialog";
import { useWorkspaces } from "../stores/workspaces";

/** Create a project from a local git repo path, name, and base branch. */
export function AddProjectDialog({
  onClose,
}: {
  onClose: () => void;
}): JSX.Element {
  const addProject = useWorkspaces((s) => s.addProject);
  const [repoPath, setRepoPath] = useState("");
  const [name, setName] = useState("");
  const [baseBranch, setBaseBranch] = useState("main");
  const [setupScript, setSetupScript] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [fieldErrors, setFieldErrors] = useState<{
    repoPath?: string;
    name?: string;
    baseBranch?: string;
  }>({});

  // Native folder picker: fill the repo path and, if the name is still blank,
  // seed it from the folder's basename (like Superset's import flow).
  const browse = async (): Promise<void> => {
    const picked = await open({
      directory: true,
      multiple: false,
      title: "Choose a git repository",
    });
    if (typeof picked !== "string") return;
    setRepoPath(picked);
    setFieldErrors((prev) => ({ ...prev, repoPath: undefined }));
    if (name.trim() === "") {
      const base = picked.split("/").filter(Boolean).pop() ?? "";
      setName(base);
    }
  };

  const submit = async (e: FormEvent): Promise<void> => {
    e.preventDefault();
    const errors: typeof fieldErrors = {};
    if (repoPath.trim() === "") errors.repoPath = "Required";
    if (name.trim() === "") errors.name = "Required";
    if (baseBranch.trim() === "") errors.baseBranch = "Required";
    setFieldErrors(errors);
    if (Object.keys(errors).length > 0) return;
    setError(null);
    setSubmitting(true);
    try {
      await addProject({
        name: name.trim(),
        repo_path: repoPath.trim(),
        base_branch: baseBranch.trim(),
        ...(setupScript.trim() ? { setup_script: setupScript.trim() } : {}),
      });
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
      setSubmitting(false);
    }
  };

  return (
    <Dialog title="Add project" onClose={onClose}>
      <form onSubmit={submit} className="flex flex-col gap-3">
        <div className="flex items-end gap-2">
          <div className="min-w-0 flex-1">
            <TextField
              label="Repository path"
              placeholder="/Users/you/code/my-repo"
              value={repoPath}
              error={fieldErrors.repoPath}
              onChange={(e) => setRepoPath(e.target.value)}
            />
          </div>
          <Button
            type="button"
            variant="ghost"
            className="h-8 shrink-0 border-line"
            onClick={() => void browse()}
          >
            <FolderOpen size={14} strokeWidth={2} />
            Browse…
          </Button>
        </div>
        <TextField
          label="Name"
          placeholder="my-repo"
          value={name}
          error={fieldErrors.name}
          onChange={(e) => setName(e.target.value)}
        />
        <TextField
          label="Base branch"
          value={baseBranch}
          error={fieldErrors.baseBranch}
          onChange={(e) => setBaseBranch(e.target.value)}
        />
        <TextField
          label="Setup script (optional)"
          placeholder="pnpm install"
          value={setupScript}
          onChange={(e) => setSetupScript(e.target.value)}
        />
        {error ? (
          <p className="text-[12px] text-[var(--status-error)]">{error}</p>
        ) : null}
        <div className="mt-1 flex items-center justify-end gap-2">
          <Button type="button" variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={submitting}>
            {submitting ? <Spinner size={14} /> : null}
            Add project
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
