import { useEffect, useRef, useState } from 'react';

import LiveEditor from '@/components/services/compose/LiveEditor';
import type { ServiceTexts } from '@/components/services/useServiceTexts';
import { cn } from '@/lib/utils';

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

/** The variables of a service. They can be secrets, so they show only once somebody asks, or has a draft of them. */
export default function EnvironmentText({ texts }: { texts: ServiceTexts }) {
    const { env, revisions, setEnv, dirty, errors, opening } = texts;
    const box = useRef<HTMLDetailsElement>(null);
    const [open, setOpen] = useState(false);
    /** The editor stays, with its undo, once it was there. */
    const [opened, setOpened] = useState(false);
    if (open && !opened) setOpened(true);
    /** Opened by the reader, not by a draft or an error. */
    const [asked, setAsked] = useState(false);

    useEffect(() => {
        if (dirty.env || errors.env) setOpen(true);
        if (errors.env) box.current?.scrollIntoView({ block: 'nearest' });
    }, [dirty.env, errors.env]);

    const count = countVariables(env);

    return (
        <details
            id="service-environment"
            ref={box}
            open={open}
            onToggle={(event) => setOpen(event.currentTarget.open)}
            className="card"
        >
            <summary
                onClick={() => setAsked(true)}
                className="flex cursor-pointer items-center gap-3 rounded-md pointer-coarse:min-h-11"
            >
                <h2 className="text-base font-medium">Environment</h2>
                <span className="text-sm text-fg-muted">
                    {count === 0 ? 'No variables' : count === 1 ? '1 variable' : `${count} variables`}
                    {dirty.env && ', not saved'}
                </span>
            </summary>
            {opened && !opening && (
                <div className={cn('mt-3 space-y-1.5', asked && 'animate-fade')}>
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
                    {errors.env && (
                        <p role="alert" className="error whitespace-pre-line">
                            {errors.env}
                        </p>
                    )}
                </div>
            )}
        </details>
    );
}
