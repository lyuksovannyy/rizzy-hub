import { useEffect, useState } from 'react';

import { getJson } from '@/lib/http';
import type { GitProvider, GitRepository } from '@/types';

type Errors = Partial<Record<'git_provider' | 'repository' | 'branch' | 'compose_path', string>>;

/** Account, repository, branch and Compose path. The repository list is a suggestion; any name works. */
export default function GitSourceFields({
    providers,
    errors,
    initial,
}: {
    providers: Pick<GitProvider, 'id' | 'name'>[];
    errors: Errors;
    initial?: { provider?: number; repository?: string; branch?: string; compose_path?: string };
}) {
    const [provider, setProvider] = useState(String(initial?.provider ?? providers[0]?.id ?? ''));
    const [repositories, setRepositories] = useState<GitRepository[]>([]);
    const [listError, setListError] = useState<string | null>(null);
    const [branch, setBranch] = useState(initial?.branch ?? 'main');

    useEffect(() => {
        if (!provider) return;
        let current = true;
        getJson<{ repositories: GitRepository[]; error: string | null }>(`/git/${provider}/repositories`)
            .then((answer) => {
                if (!current) return;
                setRepositories(answer.repositories);
                setListError(answer.error);
            })
            .catch((error: Error) => current && setListError(error.message));
        return () => {
            current = false;
        };
    }, [provider]);

    const pickRepository = (name: string) => {
        const repository = repositories.find((r) => r.full_name === name);
        if (repository) setBranch(repository.default_branch);
    };

    return (
        <>
            <label className="block">
                <span className="label">Git account</span>
                <select
                    name="git_provider"
                    className="input"
                    value={provider}
                    onChange={(e) => setProvider(e.target.value)}
                >
                    {providers.map((p) => (
                        <option key={p.id} value={p.id}>
                            {p.name}
                        </option>
                    ))}
                </select>
                {errors.git_provider && <p className="error">{errors.git_provider}</p>}
            </label>
            <label className="block">
                <span className="label">Repository</span>
                <input
                    name="repository"
                    className="input"
                    list={`repositories-${provider}`}
                    placeholder="owner/name"
                    defaultValue={initial?.repository}
                    onChange={(e) => pickRepository(e.target.value)}
                    autoComplete="off"
                />
                <datalist id={`repositories-${provider}`}>
                    {repositories.map((r) => (
                        <option key={r.full_name} value={r.full_name} />
                    ))}
                </datalist>
                {listError && <p className="text-xs text-amber-300">Couldn&apos;t list repositories: {listError}</p>}
                {errors.repository && <p className="error whitespace-pre-line">{errors.repository}</p>}
            </label>
            <div className="grid grid-cols-2 gap-3">
                <label className="block">
                    <span className="label">Branch</span>
                    <input name="branch" className="input" value={branch} onChange={(e) => setBranch(e.target.value)} />
                    {errors.branch && <p className="error">{errors.branch}</p>}
                </label>
                <label className="block">
                    <span className="label">Compose file</span>
                    <input
                        name="compose_path"
                        className="input font-mono text-xs"
                        defaultValue={initial?.compose_path ?? 'compose.yaml'}
                    />
                    {errors.compose_path && <p className="error whitespace-pre-line">{errors.compose_path}</p>}
                </label>
            </div>
        </>
    );
}
