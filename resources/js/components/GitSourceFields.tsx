import { Link } from '@inertiajs/react';
import { useEffect, useId, useState } from 'react';

import Field from '@/components/Field';
import RepositoryPicker from '@/components/git/RepositoryPicker';
import type { RepositoryAnswer } from '@/components/git/RepositoryPicker';
import { Autocomplete } from '@/components/ui/base/autocomplete';
import Icon from '@/components/ui/Icon';
import SelectField from '@/components/ui/SelectField';
import { inWords, useFieldError } from '@/lib/fieldErrors';
import { askable, loginProblem } from '@/lib/gitSource';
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

/** Typing stops this long before the repository is asked. */
const PAUSE = 500;

/** Where a service's Compose file comes from: an account or a public address, a branch and a file in it. */
export default function GitSourceFields({
    providers,
    errors,
    onReady,
    initial,
}: {
    providers: Pick<GitProvider, 'uuid' | 'name'>[];
    errors: Errors;
    /** False while the Compose file the form would send is still being looked for. */
    onReady: (ready: boolean) => void;
    initial?: { provider?: string; repository?: string; url?: string; branch?: string; compose_path?: string };
}) {
    const [provider, setProvider] = useState(initial?.url ? '' : (initial?.provider ?? providers[0]?.uuid ?? ''));
    const [repository, setRepository] = useState(initial?.repository ?? '');
    const [url, setUrl] = useState(initial?.url ?? '');
    // Empty until somebody chooses: then it is what the repository opens with, and its own Compose file.
    const [branch, setBranch] = useState(initial?.branch ?? '');
    const [path, setPath] = useState(initial?.compose_path ?? '');

    const answer = useRepositories(provider);
    const [files, branches, reading] = useRepositoryFiles(askable({ provider, repository, url }), branch);
    const problem = loginProblem(provider ? repository : url);
    const found = files?.compose_files ?? [];
    // One at the top is the app's own, and so is the only one; of many others nobody can tell.
    const preset = found.length === 1 ? found[0] : found.find((file) => !file.includes('/'));
    const isOpenChoice = found.length > 0 && !preset && path === '';
    const ready = !reading || path !== '';
    useEffect(() => onReady(ready), [ready, onReady]);

    const choose = (change: () => void) => {
        change();
        setBranch('');
        setPath('');
    };

    return (
        <>
            <SelectField
                label="Git account"
                name="git_provider"
                value={provider}
                onChange={(event) =>
                    choose(() => {
                        setProvider(event.target.value);
                        // Another account has other repositories.
                        setRepository('');
                    })
                }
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
                <SuggestingField
                    label="Branch (optional)"
                    name="branch"
                    placeholder="the repository's default"
                    options={branches}
                    listLabel="Branches"
                    value={branch}
                    preset={files?.branch ?? ''}
                    onChange={(next) => {
                        setBranch(next);
                        setPath('');
                    }}
                    error={errors.branch}
                />
                <SuggestingField
                    label="Compose file"
                    name="compose_path"
                    placeholder="deploy/compose.yaml"
                    options={found}
                    listLabel="Compose files"
                    value={path}
                    preset={reading ? '' : found.length > 0 ? (preset ?? '') : 'compose.yaml'}
                    onChange={setPath}
                    error={errors.compose_path}
                />
            </div>
            <p
                role="status"
                className={`text-xs empty:hidden ${problem || files?.error ? 'text-warning' : 'text-fg-muted'}`}
            >
                {problem ??
                    (reading
                        ? 'Reading the repository…'
                        : files?.error
                          ? `Could not list its Compose files. ${files.error}`
                          : isOpenChoice
                            ? `${found.length} Compose files, none of them at the top: pick the one to run.`
                            : files &&
                              found.length === 0 &&
                              'No Compose file has the usual name there. Type its path.')}
            </p>
        </>
    );
}

/**
 * A field that takes any text and offers what the repository has. It stays the same control while the
 * repository answers, and never changes its text under the keyboard: `preset` shows once it is left.
 */
function SuggestingField({
    label,
    name,
    placeholder,
    options,
    listLabel,
    value,
    preset,
    onChange,
    error: given,
}: {
    label: string;
    name: string;
    placeholder: string;
    options: string[];
    listLabel: string;
    /** What was chosen; empty is `preset`. */
    value: string;
    preset: string;
    onChange: (value: string) => void;
    error?: string;
}) {
    const id = useId();
    const [error, changed] = useFieldError(given);
    /** The text while the keyboard is in the field. */
    const [held, setHeld] = useState<string | null>(null);
    // A name that was picked is not a search for itself: opened again, the list shows everything.
    const [searching, setSearching] = useState(false);
    const shown = held ?? (value || preset);
    const matching = options.filter((option) => !searching || option.toLowerCase().includes(shown.toLowerCase()));
    const offered = searching && matching.length === 1 && matching[0] === shown ? [] : matching;

    return (
        <div>
            <label htmlFor={id} className="label">
                {label}
            </label>
            <Autocomplete
                id={id}
                placeholder={preset || placeholder}
                aria-invalid={error ? true : undefined}
                aria-describedby={error ? `${id}-error` : undefined}
                value={shown}
                onFocus={() => setHeld(shown)}
                onBlur={() => setHeld(null)}
                onChange={(next) => {
                    changed();
                    setSearching(true);
                    setHeld(next);
                    onChange(next);
                }}
                onOpenChange={() => setSearching(false)}
                toggle={options.length > 0}
                listLabel={listLabel}
                options={offered.map((option) => ({
                    key: option,
                    content: (
                        <>
                            <span className="min-w-0 flex-1 font-mono wrap-anywhere">{option}</span>
                            {option === shown && <Icon name="check" size={14} />}
                        </>
                    ),
                }))}
            />
            <input type="hidden" name={name} value={shown || preset} />
            {error && (
                <p id={`${id}-error`} role="alert" className="error">
                    {inWords(error, label, 'Type', placeholder)}
                </p>
            )}
        </div>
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

/**
 * What the repository has on `branch`, the branches it has, and whether that is still being read.
 * `asked` names the repository in a query, or is null while there is none to ask.
 */
function useRepositoryFiles(asked: string | null, branch: string): [RepositoryFiles | null, string[], boolean] {
    const [answer, setAnswer] = useState<{ asked: string; branch: string; files: RepositoryFiles } | null>(null);

    useEffect(() => {
        if (asked === null) return;
        let current = true;
        const settle = (files: RepositoryFiles) => current && setAnswer({ asked, branch, files });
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

    // What another repository answered says nothing about this one, nor another branch about its files.
    const ofRepository = answer?.asked === asked ? answer : null;
    const files = ofRepository?.branch === branch ? ofRepository.files : null;

    return [files, ofRepository?.files.branches ?? [], asked !== null && !files];
}
