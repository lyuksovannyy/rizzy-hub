import { useEffect, useId, useRef, useState } from 'react';
import type { KeyboardEvent } from 'react';

import Icon from '@/components/ui/Icon';
import SelectField from '@/components/ui/SelectField';
import type { GitRepository } from '@/types';

export type RepositoryAnswer = { repositories: GitRepository[]; more: boolean; error: string | null };

const ownerOf = ({ full_name }: GitRepository) => full_name.split('/')[0];

/**
 * A repository out of those the token can see, found by typing and narrowed by owner and
 * visibility. Any other owner/name can be typed as well: the list is help, not a limit.
 */
export default function RepositoryPicker({
    answer,
    initial = '',
    error,
    onPick,
}: {
    /** `null` until the provider has answered. */
    answer: RepositoryAnswer | null;
    initial?: string;
    error?: string;
    onPick: (repository: GitRepository) => void;
}) {
    const id = useId();
    const list = useRef<HTMLUListElement>(null);
    const [name, setName] = useState(initial);
    const [open, setOpen] = useState(false);
    // A name that was picked is not a search for itself: opening the list again shows everything.
    const [searching, setSearching] = useState(false);
    const [owner, setOwner] = useState('');
    const [visibility, setVisibility] = useState('');
    const [active, setActive] = useState(-1);

    const repositories = answer?.repositories ?? [];
    const owners = [...new Set(repositories.map(ownerOf))].sort((a, b) => a.localeCompare(b));
    const terms = searching ? name.toLowerCase().split(/\s+/).filter(Boolean) : [];
    const found = repositories.filter(
        (repository) =>
            (!owner || ownerOf(repository) === owner) &&
            (!visibility || repository.private === (visibility === 'private')) &&
            terms.every((term) => repository.full_name.toLowerCase().includes(term)),
    );
    const shown = open && repositories.length > 0;

    useEffect(() => {
        list.current?.children[active]?.scrollIntoView({ block: 'nearest' });
    }, [active]);

    const pick = (repository: GitRepository) => {
        setName(repository.full_name);
        setSearching(false);
        setOpen(false);
        setActive(-1);
        onPick(repository);
    };
    const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
        if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
            event.preventDefault();
            if (!shown) return setOpen(true);
            const step = event.key === 'ArrowDown' ? 1 : -1;
            setActive((current) =>
                found.length === 0 ? -1 : (Math.max(current, step > 0 ? -1 : 0) + step + found.length) % found.length,
            );
        } else if (event.key === 'Enter' && shown && found[active]) {
            event.preventDefault();
            pick(found[active]);
        } else if (event.key === 'Escape' && shown) {
            // Closes the list, not the dialog around it.
            event.preventDefault();
            event.stopPropagation();
            setOpen(false);
        }
    };

    return (
        <div
            className="space-y-3"
            onBlur={(event) => !event.currentTarget.contains(event.relatedTarget) && setOpen(false)}
        >
            <div>
                <label htmlFor={id} className="label">
                    Repository
                </label>
                <input
                    id={id}
                    name="repository"
                    className="input"
                    role="combobox"
                    aria-expanded={shown}
                    aria-controls={`${id}-list`}
                    aria-autocomplete="list"
                    aria-activedescendant={shown && found[active] ? `${id}-${active}` : undefined}
                    aria-invalid={error ? true : undefined}
                    aria-describedby={`${error ? `${id}-error ` : ''}${id}-hint`}
                    placeholder="owner/name"
                    autoComplete="off"
                    spellCheck={false}
                    value={name}
                    onClick={() => setOpen(true)}
                    onChange={(event) => {
                        const typed = event.target.value;
                        setName(typed);
                        setSearching(true);
                        setOpen(true);
                        setActive(-1);
                        const exact = repositories.find(({ full_name }) => full_name === typed);
                        if (exact) onPick(exact);
                    }}
                    onKeyDown={onKeyDown}
                />
                {error && (
                    <p id={`${id}-error`} role="alert" className="error whitespace-pre-line">
                        {error}
                    </p>
                )}
                <p id={`${id}-hint`} className={`mt-1.5 text-xs ${answer?.error ? 'text-warning' : 'text-fg-muted'}`}>
                    {!answer
                        ? 'Reading the list of repositories…'
                        : answer.error
                          ? `Could not list repositories: ${answer.error} You can still type owner/name.`
                          : answer.more
                            ? `The first ${repositories.length} repositories are listed. Type owner/name for any other.`
                            : 'Type to search, or enter any owner/name the token can read.'}
                </p>
            </div>
            {shown && (
                <div className="animate-fade space-y-3 rounded-lg border border-line p-3">
                    <div className="grid gap-3 sm:grid-cols-2">
                        <SelectField
                            label="Owner"
                            value={owner}
                            onChange={(event) => {
                                setOwner(event.target.value);
                                setActive(-1);
                            }}
                            options={[
                                { value: '', label: 'Any owner' },
                                ...owners.map((value) => ({ value, label: value })),
                            ]}
                        />
                        <SelectField
                            label="Visibility"
                            value={visibility}
                            onChange={(event) => {
                                setVisibility(event.target.value);
                                setActive(-1);
                            }}
                            options={[
                                { value: '', label: 'Public and private' },
                                { value: 'public', label: 'Public' },
                                { value: 'private', label: 'Private' },
                            ]}
                        />
                    </div>
                    <p role="status" className="text-xs text-fg-muted">
                        {found.length === 0
                            ? 'No repositories match.'
                            : `${found.length} of ${repositories.length} repositories`}
                    </p>
                    <ul
                        ref={list}
                        id={`${id}-list`}
                        role="listbox"
                        aria-label="Repositories"
                        className="max-h-56 overflow-y-auto"
                    >
                        {found.map((repository, index) => (
                            <li
                                key={repository.full_name}
                                id={`${id}-${index}`}
                                role="option"
                                aria-selected={repository.full_name === name}
                                // Keeps the focus in the field, which is what the arrow keys work from.
                                onMouseDown={(event) => event.preventDefault()}
                                onClick={() => pick(repository)}
                                className={`flex min-h-9 cursor-pointer items-center gap-3 rounded-lg px-2 py-1.5 text-sm hover:bg-hover pointer-coarse:min-h-11 ${index === active ? 'bg-hover' : ''}`}
                            >
                                <Icon
                                    name={repository.private ? 'lock' : 'domains'}
                                    size={14}
                                    className="shrink-0 text-fg-muted"
                                />
                                <span className="min-w-0 flex-1 font-mono wrap-anywhere">{repository.full_name}</span>
                                <span className="shrink-0 text-xs text-fg-muted">
                                    {repository.private ? 'Private' : 'Public'}
                                </span>
                                {repository.full_name === name && <Icon name="check" size={14} />}
                            </li>
                        ))}
                    </ul>
                </div>
            )}
        </div>
    );
}
