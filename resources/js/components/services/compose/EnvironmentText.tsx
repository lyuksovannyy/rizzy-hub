import { useEffect, useRef, useState } from 'react';

import LiveEditor from '@/components/services/compose/LiveEditor';
import type { ServiceTexts } from '@/components/services/useServiceTexts';

/** How many variables a text sets, as the hub reads it: the last line of a name counts. */
export function countVariables(env: string): number {
    const names = env
        .split(/\r\n?|\n/)
        .map((line) => line.trim())
        .filter((line) => !line.startsWith('#') && line.indexOf('=') > 0)
        .map((line) => line.slice(0, line.indexOf('=')).trim());

    return new Set(names).size;
}

/** An environment with an empty line for each of `names`, to be filled in. */
export const withVariables = (env: string, names: string[]) =>
    `${env}${env === '' || env.endsWith('\n') ? '' : '\n'}${names.map((name) => `${name}=\n`).join('')}`;

/** The variables of a service. They can be secrets, so only the reader opens them: not a draft, nor an error. */
export default function EnvironmentText({
    texts,
    open,
    onOpenChange,
}: {
    texts: ServiceTexts;
    open: boolean;
    onOpenChange: (open: boolean) => void;
}) {
    const { env, revisions, setEnv, dirty, errors, opening } = texts;
    const box = useRef<HTMLElement>(null);
    /** The editor stays, with its undo, once it was there. */
    const [opened, setOpened] = useState(false);
    if (open && !opened) setOpened(true);

    useEffect(() => {
        if (errors.env) box.current?.scrollIntoView({ block: 'nearest' });
    }, [errors.env]);

    const count = countVariables(env);

    return (
        <section id="service-environment" ref={box} className="card space-y-3">
            <details open={open} onToggle={(event) => onOpenChange(event.currentTarget.open)}>
                <summary className="flex cursor-pointer items-center gap-3 rounded-md pointer-coarse:min-h-11">
                    <h2 className="text-base font-medium">Environment</h2>
                    <span className="text-sm text-fg-muted">
                        {count === 0 ? 'No variables' : count === 1 ? '1 variable' : `${count} variables`}
                        {dirty.env && ', not saved'}
                    </span>
                </summary>
                {opened && !opening && (
                    <div className="mt-3 animate-fade space-y-1.5">
                        <p className="text-xs text-fg-muted">KEY=value on each line. The hub stores them encrypted.</p>
                        <LiveEditor
                            text={env}
                            revision={revisions.env}
                            onChange={(text) => setEnv(text, 'typing')}
                            label="Environment"
                            language="ini"
                            rows={8}
                            sizeKey="environment"
                            placeholder="TZ=Europe/Berlin"
                        />
                    </div>
                )}
            </details>
            {/* Outside, so it is read while they stay closed. */}
            {errors.env && (
                <p role="alert" className="error whitespace-pre-line">
                    {errors.env}
                </p>
            )}
        </section>
    );
}
