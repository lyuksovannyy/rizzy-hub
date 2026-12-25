import { useState } from 'react';

import Breakable from '@/components/ui/Breakable';
import LogView from '@/components/ui/LogView';
import { getJson } from '@/lib/http';
import type { DeployedVersion } from '@/types/history';

/** What a deployment deployed, fetched when asked for. After a rollback this is where the newer Compose file still is. */
export default function DeployedSnapshot({ url }: { url: string }) {
    const [version, setVersion] = useState<DeployedVersion | null>(null);
    const [state, setState] = useState<'closed' | 'loading' | 'failed'>('closed');

    if (!version) {
        const load = () => {
            setState('loading');
            getJson<DeployedVersion>(url)
                .then(setVersion)
                .catch(() => setState('failed'));
        };

        return (
            <div className="flex flex-wrap items-center gap-3">
                <button type="button" className="btn-ghost" onClick={load}>
                    {state === 'loading' ? 'Loading…' : 'Show what was deployed'}
                </button>
                {state === 'failed' && (
                    <span role="alert" className="text-sm text-danger">
                        Could not load it. Full access may be locked.
                    </span>
                )}
            </div>
        );
    }

    return (
        <div className="space-y-2">
            <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-xs">
                {version.commit && (
                    <>
                        <dt className="text-fg-muted">Commit</dt>
                        <dd className="font-mono wrap-anywhere">{version.commit}</dd>
                    </>
                )}
                {Object.entries(version.images ?? {}).map(([service, id]) => (
                    <div key={service} className="contents">
                        <dt className="text-fg-muted">Image of {service}</dt>
                        <dd className="font-mono wrap-anywhere">{id}</dd>
                    </div>
                ))}
                {version.variables.length > 0 && (
                    <>
                        <dt className="text-fg-muted">Variables</dt>
                        <dd className="font-mono">
                            <Breakable>{version.variables.join(', ')}</Breakable>
                        </dd>
                    </>
                )}
            </dl>
            <LogView label="Compose file as deployed" text={version.compose ?? ''} />
        </div>
    );
}
