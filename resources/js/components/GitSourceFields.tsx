import { useEffect, useState } from 'react';

import Field from '@/components/Field';
import RepositoryPicker from '@/components/git/RepositoryPicker';
import type { RepositoryAnswer } from '@/components/git/RepositoryPicker';
import SelectField from '@/components/ui/SelectField';
import { getJson } from '@/lib/http';
import type { GitProvider } from '@/types';

type Errors = Partial<Record<'git_provider' | 'repository' | 'branch' | 'compose_path', string>>;

/** Account, repository, branch and Compose path of a service that deploys from Git. */
export default function GitSourceFields({
    providers,
    errors,
    initial,
}: {
    providers: Pick<GitProvider, 'uuid' | 'name'>[];
    errors: Errors;
    initial?: { provider?: string; repository?: string; branch?: string; compose_path?: string };
}) {
    const [provider, setProvider] = useState(initial?.provider ?? providers[0]?.uuid ?? '');
    const [answer, setAnswer] = useState<RepositoryAnswer | null>(null);
    const [branch, setBranch] = useState(initial?.branch ?? 'main');

    useEffect(() => {
        if (!provider) return;
        let current = true;
        setAnswer(null);
        getJson<RepositoryAnswer>(`/git/${provider}/repositories`)
            .then((next) => current && setAnswer(next))
            .catch(
                (error: Error) => current && setAnswer({ repositories: [], more: false, error: `${error.message}.` }),
            );
        return () => {
            current = false;
        };
    }, [provider]);

    return (
        <>
            <SelectField
                label="Git account"
                name="git_provider"
                value={provider}
                onChange={(event) => setProvider(event.target.value)}
                options={providers.map(({ uuid, name }) => ({ value: uuid, label: name }))}
                error={errors.git_provider}
            />
            <RepositoryPicker
                key={provider}
                answer={answer}
                initial={initial?.repository}
                error={errors.repository}
                onPick={({ default_branch }) => setBranch(default_branch)}
            />
            <div className="grid gap-3 sm:grid-cols-2">
                <Field
                    label="Branch"
                    name="branch"
                    value={branch}
                    onChange={(event) => setBranch(event.target.value)}
                    error={errors.branch}
                />
                <Field
                    label="Compose file"
                    name="compose_path"
                    defaultValue={initial?.compose_path ?? 'compose.yaml'}
                    error={errors.compose_path}
                />
            </div>
        </>
    );
}
