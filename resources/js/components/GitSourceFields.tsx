import { Link } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import Field from '@/components/Field';
import RepositoryPicker from '@/components/git/RepositoryPicker';
import type { RepositoryAnswer } from '@/components/git/RepositoryPicker';
import SelectField from '@/components/ui/SelectField';
import { askable } from '@/lib/gitSource';
import { getJson } from '@/lib/http';
import type { GitProvider } from '@/types';

type Errors = Partial<Record<'git_provider' | 'repository' | 'git_url' | 'branch' | 'compose_path', string>>;

/** What a repository offers, from `GET /git-files`. */
interface RepositoryFiles {
    branch: string | null;
    branches: string[];
    compose_files: string[];
    error: string | null;
}

/** Stands for a path that is typed. No file has this name. */
const ANOTHER = '/';
/** Typing stops this long before the repository is asked. */
const PAUSE = 500;

/** Where a service's Compose file comes from: an account or a public address, a branch and a file in it. */
export default function GitSourceFields({
    providers,
    errors,
    initial,
}: {
    providers: Pick<GitProvider, 'uuid' | 'name'>[];
    errors: Errors;
    initial?: { provider?: string; repository?: string; url?: string; branch?: string; compose_path?: string };
}) {
    const [provider, setProvider] = useState(initial?.url ? '' : (initial?.provider ?? providers[0]?.uuid ?? ''));
    const [repository, setRepository] = useState(initial?.repository ?? '');
    const [url, setUrl] = useState(initial?.url ?? '');
    // Empty until somebody chooses: then it is what the repository opens with, and its first Compose file.
    const [branch, setBranch] = useState(initial?.branch ?? '');
    const [path, setPath] = useState(initial?.compose_path ?? '');
    // A path that is typed: over the one shown, or because "Another path…" was chosen.
    const [typing, setTyping] = useState<'over' | 'another' | null>(null);

    const answer = useRepositories(provider);
    const [files, reading] = useRepositoryFiles(askable({ provider, repository, url }), branch);

    const choose = (change: () => void) => {
        change();
        setBranch('');
        setPath('');
        setTyping(null);
    };
    const shownBranch = branch || files?.branch || '';
    const found = files?.compose_files ?? [];
    const shownPath = path || found[0] || 'compose.yaml';
    const listed = found.includes(shownPath) && !typing;

    return (
        <>
            <SelectField
                label="Git account"
                name="git_provider"
                value={provider}
                onChange={(event) => choose(() => setProvider(event.target.value))}
                options={[
                    ...providers.map(({ uuid, name }) => ({ value: uuid, label: name })),
                    { value: '', label: 'No account (public link)' },
                ]}
                hint={
                    !provider && (
                        <>
                            For a repository anyone can read. A private one needs{' '}
                            <Link href="/git" className="text-accent-ink hover:underline">
                                a connected account
                            </Link>
                            .
                        </>
                    )
                }
                error={errors.git_provider}
            />
            {provider ? (
                <RepositoryPicker
                    key={provider}
                    answer={answer}
                    initial={repository}
                    error={errors.repository}
                    onChange={(name) => choose(() => setRepository(name))}
                />
            ) : (
                <Field
                    label="Repository address"
                    name="git_url"
                    type="url"
                    placeholder="https://github.com/me/blog"
                    maxLength={500}
                    spellCheck={false}
                    value={url}
                    onChange={(event) => choose(() => setUrl(event.target.value))}
                    error={errors.git_url}
                />
            )}
            <div className="grid items-start gap-3 sm:grid-cols-2">
                {files && files.branches.length > 0 ? (
                    <SelectField
                        label="Branch"
                        name="branch"
                        value={shownBranch}
                        onChange={(event) => {
                            setBranch(event.target.value);
                            setPath('');
                            setTyping(null);
                        }}
                        options={[...new Set([shownBranch, ...files.branches])].map((value) => ({
                            value,
                            label: value,
                        }))}
                        error={errors.branch}
                    />
                ) : (
                    <Field
                        label="Branch (optional)"
                        name="branch"
                        placeholder="the repository's default"
                        value={branch}
                        onChange={(event) => setBranch(event.target.value)}
                        error={errors.branch}
                    />
                )}
                {listed ? (
                    <div>
                        <SelectField
                            label="Compose file"
                            value={shownPath}
                            onChange={({ target }) => {
                                if (target.value === ANOTHER) {
                                    setPath('');
                                    setTyping('another');
                                } else setPath(target.value);
                            }}
                            options={[
                                ...found.map((value) => ({ value, label: value })),
                                { value: ANOTHER, label: 'Another path…' },
                            ]}
                            error={errors.compose_path}
                        />
                        <input type="hidden" name="compose_path" value={shownPath} />
                    </div>
                ) : (
                    <Field
                        // A new field, so that the keyboard follows the choice that brought it.
                        key={typing === 'another' ? 'another' : 'path'}
                        autoFocus={typing === 'another'}
                        label="Compose file"
                        name="compose_path"
                        value={typing ? path : shownPath}
                        placeholder="deploy/compose.yaml"
                        spellCheck={false}
                        onChange={(event) => {
                            setTyping((now) => now ?? 'over');
                            setPath(event.target.value);
                        }}
                        error={errors.compose_path}
                    />
                )}
            </div>
            <p role="status" className={`text-xs empty:hidden ${files?.error ? 'text-warning' : 'text-fg-muted'}`}>
                {reading
                    ? 'Reading the repository…'
                    : files?.error
                      ? `Could not list its Compose files. ${files.error}`
                      : files && found.length === 0 && 'No Compose file has the usual name there. Type its path.'}
            </p>
        </>
    );
}

function useRepositories(provider: string): RepositoryAnswer | null {
    const [answer, setAnswer] = useState<RepositoryAnswer | null>(null);

    useEffect(() => {
        setAnswer(null);
        if (!provider) return;
        let current = true;
        getJson<RepositoryAnswer>(`/git/${provider}/repositories`)
            .then((next) => current && setAnswer(next))
            .catch(
                (error: Error) => current && setAnswer({ repositories: [], more: false, error: `${error.message}.` }),
            );
        return () => {
            current = false;
        };
    }, [provider]);

    return answer;
}

/** `asked` names the repository in a query, or is null while there is none to ask. */
function useRepositoryFiles(asked: string | null, branch: string): [RepositoryFiles | null, boolean] {
    const [answer, setAnswer] = useState<{ asked: string; files: RepositoryFiles } | null>(null);
    const [reading, setReading] = useState(false);

    useEffect(() => {
        setReading(asked !== null);
        if (asked === null) return;
        let current = true;
        const settle = (files: RepositoryFiles) => {
            if (!current) return;
            setAnswer({ asked, files });
            setReading(false);
        };
        const wait = setTimeout(() => {
            getJson<RepositoryFiles>(`/git-files?${asked}&branch=${encodeURIComponent(branch)}`)
                .then(settle)
                .catch((error: Error) =>
                    settle({ branch: null, branches: [], compose_files: [], error: `${error.message}.` }),
                );
        }, PAUSE);
        return () => {
            current = false;
            clearTimeout(wait);
        };
    }, [asked, branch]);

    // What another repository answered says nothing about this one.
    return [answer?.asked === asked ? answer.files : null, reading];
}
