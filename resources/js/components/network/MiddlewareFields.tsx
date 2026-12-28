import { useEffect, useId, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import type { Host, Protocol } from '@/components/network/hosts';
import MiddlewareForm from '@/components/network/MiddlewareForm';
import { changesOf, GONE, pickedWith, signInOf, whyNot } from '@/components/network/middlewares';
import type { AuthentikInstall, MiddlewareChoices } from '@/components/network/middlewares';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Icon from '@/components/ui/Icon';
import SelectField from '@/components/ui/SelectField';
import { getJson } from '@/lib/http';
import { cn } from '@/lib/utils';

/** The title of a dialog while it shows the form of a new middleware. */
export const ADD_MIDDLEWARE = 'Add a middleware';

/**
 * What stands in front of a host, for the form of a new one or of `host`: the Authentik sign-in, the
 * built-in middlewares and the person's own. Put `fields` into the form, spread `changes` into what it
 * sends, hide it while `creating`, and draw `creator` beside it: a form can't stand inside another.
 */
export function useMiddlewares({
    host,
    protocol,
    proxied,
    onCreating,
}: {
    host?: Host;
    protocol: Protocol;
    /** Whether it goes through Cloudflare. */
    proxied: boolean;
    /** Told when the dialog shows the form of a new middleware instead, and when it is back. */
    onCreating: (creating: boolean) => void;
}) {
    const [choices, setChoices] = useState<MiddlewareChoices | null>(null);
    const [failed, setFailed] = useState(false);
    const [picked, setPicked] = useState(() => host?.middlewares.map(({ value }) => value) ?? []);
    const [signIn, setSignIn] = useState(() => signInOf(host));
    const [creating, setCreating] = useState(false);
    /** The one that was just made here, which the keyboard goes on from. */
    const [made, setMade] = useState<string>();
    const opener = useRef<HTMLButtonElement>(null);

    useEffect(() => {
        let current = true;
        getJson<MiddlewareChoices>('/middleware-choices')
            .then((answer) => current && setChoices(answer))
            .catch(() => current && setFailed(true));
        return () => {
            current = false;
        };
    }, []);

    // Back where the keyboard was, once the form is drawn again.
    const wasCreating = useRef(false);
    useEffect(() => {
        if (wasCreating.current && !creating) opener.current?.focus();
        if (wasCreating.current !== creating) onCreating(creating);
        wasCreating.current = creating;
    }, [creating, onCreating]);
    // Closed on that form, the dialog opens on the domain again.
    useEffect(() => () => onCreating(false), [onCreating]);

    const leaveCreator = () => setCreating(false);
    const added = () => {
        leaveCreator();
        getJson<MiddlewareChoices>('/middleware-choices')
            .then((answer) => {
                const known = choices?.middlewares.map(({ value }) => value) ?? [];
                const fresh = answer.middlewares.filter(({ value }) => !known.includes(value));
                setChoices(answer);
                setPicked((before) => pickedWith(fresh, { all: answer.middlewares, picked: before, signIn, proxied }));
                setMade(fresh.at(-1)?.value);
            })
            .catch(() => {
                setFailed(true);
                opener.current?.focus();
            });
    };

    const web = protocol === 'http';

    return {
        fields: (errors: { middlewares?: string; authentik?: string }) =>
            web && (
                <Fields
                    host={host}
                    choices={choices}
                    failed={failed}
                    picked={picked}
                    made={made}
                    onPick={setPicked}
                    signIn={signIn}
                    onSignIn={setSignIn}
                    proxied={proxied}
                    errors={errors}
                    create={
                        <Button
                            ref={opener}
                            type="button"
                            variant="ghost"
                            size="sm"
                            icon="add"
                            onClick={() => setCreating(true)}
                        >
                            Add middleware
                        </Button>
                    }
                />
            ),
        changes: web ? changesOf(host, { picked, signIn }) : {},
        creating,
        creator: creating && (
            <section ref={focusFirstControl} aria-label="Add middleware">
                <MiddlewareForm onClose={leaveCreator} onSaved={added} />
            </section>
        ),
    };
}

const focusFirstControl = (section: HTMLElement | null) =>
    section?.querySelector<HTMLElement>('select, input')?.focus();
const focusIt = (control: HTMLElement | null) => control?.focus();

function Fields({
    host,
    choices,
    failed,
    picked,
    made,
    onPick,
    signIn,
    onSignIn,
    proxied,
    errors,
    create,
}: {
    host?: Host;
    choices: MiddlewareChoices | null;
    failed: boolean;
    picked: string[];
    /** Takes the focus once it is in the list. */
    made?: string;
    onPick: (picked: string[]) => void;
    signIn: string;
    onSignIn: (signIn: string) => void;
    proxied: boolean;
    errors: { middlewares?: string; authentik?: string };
    create: ReactNode;
}) {
    const id = useId();
    const managed = host?.managed ?? false;
    const all = choices?.middlewares ?? [];
    const chosen = all.filter(({ value }) => picked.includes(value));

    return (
        <div role="group" aria-labelledby={`${id}-label`} aria-describedby={`${id}-help`}>
            <div className="mb-1.5 flex min-h-7 items-center justify-between gap-3">
                <span id={`${id}-label`} className="label mb-0">
                    {managed ? 'Sign-in' : 'Middlewares'}
                </span>
                {!managed && choices && create}
            </div>
            <p id={`${id}-help`} className="mb-1 text-xs text-fg-muted">
                {managed
                    ? 'The hub’s own parts use this name, so nothing else can stand in front of it.'
                    : 'What a request goes through before it reaches the app.'}
            </p>
            {!choices ? (
                <p role="status" className="py-2 text-sm text-fg-muted">
                    {failed
                        ? 'Could not read the middlewares: the hub did not answer. Saving leaves them as they are.'
                        : 'Reading the middlewares…'}
                </p>
            ) : (
                <div className="divide-y divide-line">
                    <SignIn
                        host={host}
                        installs={choices.installs}
                        value={signIn}
                        onChange={onSignIn}
                        password={chosen.find(({ kind }) => kind === 'basic_auth')?.name}
                        error={errors.authentik}
                    />
                    {!managed &&
                        all.map((choice) => {
                            const isPicked = picked.includes(choice.value);
                            const reason = whyNot(choice, { picked: chosen, signIn, proxied });
                            return (
                                <Row
                                    key={choice.value}
                                    name={choice.name}
                                    checked={isPicked}
                                    focused={choice.value === made}
                                    onChange={(on) =>
                                        onPick(
                                            on
                                                ? [...picked, choice.value]
                                                : picked.filter((value) => value !== choice.value),
                                        )
                                    }
                                    reason={reason}
                                >
                                    {choice.summary}
                                </Row>
                            );
                        })}
                </div>
            )}
            {errors.middlewares && (
                <p role="alert" className="error">
                    {errors.middlewares}
                </p>
            )}
        </div>
    );
}

/** One thing to tick. One that is ticked can always be taken off, also when it can't stay. */
function Row({
    name,
    icon,
    checked,
    focused = false,
    onChange,
    reason,
    children,
}: {
    name: string;
    icon?: ReactNode;
    checked: boolean;
    /** It has the focus from the start. */
    focused?: boolean;
    onChange: (checked: boolean) => void;
    /** Why it can't be used. */
    reason?: string | null;
    children: ReactNode;
}) {
    const id = useId();
    const blocked = Boolean(reason) && !checked;

    return (
        <label
            className={cn(
                'flex items-start gap-3 py-2.5 text-sm pointer-coarse:min-h-11',
                blocked ? 'cursor-not-allowed' : 'cursor-pointer',
            )}
        >
            <Checkbox
                ref={focused ? focusIt : undefined}
                checked={checked}
                disabled={blocked}
                aria-describedby={`${id}-about`}
                onCheckedChange={(on) => onChange(on)}
            />
            <span className="min-w-0 flex-1">
                <span className={cn('flex items-center gap-1.5 wrap-anywhere', blocked && 'text-fg-muted')}>
                    {name}
                    {icon}
                </span>
                <span
                    id={`${id}-about`}
                    className={cn('block text-xs/5 wrap-anywhere', reason && checked ? 'text-danger' : 'text-fg-muted')}
                >
                    {reason ?? children}
                </span>
            </span>
        </label>
    );
}

function SignIn({
    host,
    installs,
    value,
    onChange,
    password,
    error,
}: {
    host?: Host;
    installs: AuthentikInstall[];
    value: string;
    onChange: (signIn: string) => void;
    /** The middleware that asks for a password already. */
    password?: string;
    error?: string;
}) {
    const before = signInOf(host);
    const lost = before === GONE;
    const usable = installs.filter(({ uuid, blocked }) => !blocked || uuid === before);
    // What a tick means: what the host had, else the first that can be used.
    const first = before || usable[0]?.uuid;
    const reason = !first
        ? (installs[0]?.blocked ?? 'Set up Authentik on the Single sign-on page first.')
        : password
          ? `Not together with ${password}, which asks for a password.`
          : null;

    return (
        <div>
            <Row
                name="Sign in with Authentik"
                icon={<Icon name="sso" size={14} className="text-fg-muted" />}
                checked={value !== ''}
                onChange={(on) => onChange(on ? (first ?? '') : '')}
                reason={reason}
            >
                {value === GONE
                    ? 'Closed: its Authentik is gone. Pick another one, or take the tick off to open it.'
                    : before && !value
                      ? 'Whoever reaches it gets in as soon as this is saved.'
                      : 'Nobody gets in without it. While Authentik is down, the name answers 503.'}
            </Row>
            {value !== '' && (lost || installs.length > 1) && (
                <div className="pb-3 pl-8">
                    <SelectField
                        label="Which Authentik"
                        value={value}
                        onChange={(event) => onChange(event.target.value)}
                        options={[
                            ...(lost ? [{ value: GONE, label: 'Closed: its Authentik is gone' }] : []),
                            ...installs.map(({ uuid, name, project, blocked }) => ({
                                value: uuid,
                                label: `${name}${project ? ` (${project})` : ''}${blocked ? ', not ready' : ''}`,
                                disabled: Boolean(blocked) && uuid !== before,
                            })),
                        ]}
                    />
                </div>
            )}
            {error && (
                <p role="alert" className="error mb-2">
                    {error}
                </p>
            )}
        </div>
    );
}
