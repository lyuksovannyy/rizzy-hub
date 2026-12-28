import { Form } from '@inertiajs/react';
import { useId, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import { kindLabel } from '@/components/network/middlewares';
import type { MiddlewareKind, OwnKind } from '@/components/network/middlewares';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Icon from '@/components/ui/Icon';
import Reason from '@/components/ui/Reason';
import SelectField from '@/components/ui/SelectField';
import { useFieldError } from '@/lib/fieldErrors';

/** The options of a middleware as the hub sends them: of a login only its name, and of a request header, which is often a key, not its value. */
export interface MiddlewareOptions {
    sources?: string[];
    users?: { name: string }[];
    average?: number;
    burst?: number;
    period?: number;
    to?: 'host' | 'path';
    target?: string;
    permanent?: boolean;
    paths?: string[];
    headers?: KnownHeader[];
}

interface KnownHeader {
    name: string;
    value?: string;
    /** Instead of the value. */
    has_value?: boolean;
}

/** A middleware somebody made. */
export interface OwnMiddleware {
    uuid: string;
    name: string;
    kind: MiddlewareKind;
    /** Null when they can't be read any more. */
    options: MiddlewareOptions | null;
}

type Errors = Partial<Record<string, string>>;

const kinds: { value: OwnKind; hint: string; example: string }[] = [
    { value: 'ip_allow', hint: 'Only these addresses get in. Everybody else meets a 403.', example: 'Office' },
    {
        value: 'basic_auth',
        hint: 'The browser asks for a user and a password before anything else.',
        example: 'Family',
    },
    {
        value: 'rate_limit',
        hint: 'Whoever asks too often from one address gets a 429 for a while.',
        example: 'Slow down bots',
    },
    {
        value: 'redirect',
        hint: 'Sends visitors to another name, or opens a name at a path of its own.',
        example: 'Old name',
    },
    { value: 'strip_prefix', hint: 'Takes the start of the path off before the app sees it.', example: 'API prefix' },
    { value: 'request_headers', hint: 'Sets headers of the request before the app sees it.', example: 'Tenant header' },
    {
        value: 'response_headers',
        hint: 'Sets headers of the answer before the browser sees it.',
        example: 'No indexing',
    },
];

/** Adds a middleware, or changes the one given. Its kind stays: names that have it expect that. */
export default function MiddlewareForm({
    middleware,
    onClose,
    onSaved = onClose,
}: {
    middleware?: OwnMiddleware;
    onClose: () => void;
    onSaved?: () => void;
}) {
    const [kind, setKind] = useState<MiddlewareKind>(middleware?.kind ?? 'ip_allow');
    const about = kinds.find(({ value }) => value === kind);
    const lines = (text: unknown) => (typeof text === 'string' ? text.split(/[\n,]/).map((line) => line.trim()) : []);

    return (
        <Form
            action={middleware ? `/middlewares/${middleware.uuid}` : '/middlewares'}
            method={middleware ? 'put' : 'post'}
            transform={({ sources, paths, ...data }) => ({
                ...data,
                kind,
                ...(sources !== undefined && { sources: lines(sources).filter(Boolean) }),
                ...(paths !== undefined && { paths: lines(paths).filter(Boolean) }),
            })}
            options={{ preserveScroll: true }}
            onSuccess={onSaved}
            className="space-y-4"
        >
            {({ errors, processing }) => (
                <>
                    {middleware && !middleware.options && (
                        <Reason>
                            The hub can no longer read its options, because APP_KEY has changed. Enter them again.
                        </Reason>
                    )}
                    {!middleware && (
                        <SelectField
                            label="What it does"
                            value={kind}
                            onChange={(event) => setKind(event.target.value as OwnKind)}
                            options={kinds.map(({ value }) => ({ value, label: kindLabel[value] }))}
                            hint={about?.hint}
                            error={errors.kind}
                        />
                    )}
                    <Field
                        label="Name"
                        name="name"
                        placeholder={about?.example}
                        maxLength={60}
                        autoComplete="off"
                        defaultValue={middleware?.name}
                        error={errors.name}
                    />
                    <Options key={kind} kind={kind} options={middleware?.options ?? {}} errors={errors} />
                    <DialogActions
                        onClose={onClose}
                        processing={processing}
                        label={middleware ? 'Save middleware' : 'Add middleware'}
                        busyLabel={middleware ? 'Saving…' : 'Adding…'}
                    />
                </>
            )}
        </Form>
    );
}

function Options({ kind, options, errors }: { kind: MiddlewareKind; options: MiddlewareOptions; errors: Errors }) {
    const [to, setTo] = useState(options.to ?? 'host');

    switch (kind) {
        case 'ip_allow':
            return (
                <Lines
                    label="Addresses"
                    name="sources"
                    lines={options.sources}
                    placeholder={'192.168.1.0/24\n203.0.113.7'}
                    hint="One per line: an address, or a network such as 192.168.1.0/24."
                    error={firstOf(errors, 'sources')}
                />
            );
        case 'basic_auth':
            return <Logins known={options.users ?? []} errors={errors} />;
        case 'rate_limit':
            return (
                <div className="grid gap-4 sm:grid-cols-3">
                    <Amount label="Requests" name="average" value={options.average ?? 100} error={errors.average} />
                    <Amount label="Per seconds" name="period" value={options.period ?? 1} error={errors.period} />
                    <Amount label="At once" name="burst" value={options.burst ?? 200} error={errors.burst} />
                </div>
            );
        case 'redirect':
            return (
                <>
                    <SelectField
                        label="Where to"
                        name="to"
                        value={to}
                        onChange={(event) => setTo(event.target.value as 'host' | 'path')}
                        options={[
                            { value: 'host', label: 'Another name' },
                            { value: 'path', label: 'A path of the same name' },
                        ]}
                        hint={
                            to === 'host'
                                ? 'Every address goes to the same path there.'
                                : 'Only the bare name goes there. Every other address stays.'
                        }
                        error={errors.to}
                    />
                    <Field
                        key={to}
                        label={to === 'host' ? 'Name' : 'Path'}
                        name="target"
                        className="input font-mono"
                        placeholder={to === 'host' ? 'new.example.com' : '/admin/'}
                        autoCapitalize="none"
                        autoComplete="off"
                        spellCheck={false}
                        defaultValue={to === options.to ? options.target : undefined}
                        error={errors.target}
                    />
                    <label className="tap-line flex items-start gap-2 text-sm">
                        <Checkbox name="permanent" value="1" defaultChecked={options.permanent} />
                        <span>
                            Permanent
                            <span className="block text-xs text-fg-muted">
                                Browsers remember it, also after you take it off.
                            </span>
                        </span>
                    </label>
                </>
            );
        case 'strip_prefix':
            return (
                <Lines
                    label="Paths"
                    name="paths"
                    lines={options.paths}
                    placeholder="/api"
                    hint="One per line. With /api the app sees /v1 when the browser asks for /api/v1."
                    error={firstOf(errors, 'paths')}
                />
            );
        default:
            return <Headers known={options.headers ?? []} secret={kind === 'request_headers'} errors={errors} />;
    }
}

/** The error of a list, or of whichever of its lines has one. */
const firstOf = (errors: Errors, name: string) =>
    errors[name] ?? Object.entries(errors).find(([field]) => field.startsWith(`${name}.`))?.[1];

function Amount({ label, name, value, error }: { label: string; name: string; value: number; error?: string }) {
    return (
        <Field label={label} name={name} type="number" inputMode="numeric" min={1} defaultValue={value} error={error} />
    );
}

/** A few short values, one on each line. */
function Lines({
    label,
    name,
    lines = [],
    placeholder,
    hint,
    error: given,
}: {
    label: string;
    name: string;
    lines?: string[];
    placeholder: string;
    hint: string;
    error?: string;
}) {
    const id = useId();
    const [error, changed] = useFieldError(given);

    return (
        <div>
            <label htmlFor={id} className="label">
                {label}
            </label>
            <textarea
                id={id}
                name={name}
                className="input font-mono"
                rows={Math.min(8, Math.max(3, lines.length + 1))}
                defaultValue={lines.join('\n')}
                placeholder={placeholder}
                autoCapitalize="none"
                autoComplete="off"
                spellCheck={false}
                aria-invalid={error ? true : undefined}
                aria-describedby={`${error ? `${id}-error ` : ''}${id}-hint`}
                onInput={changed}
            />
            {error && (
                <p id={`${id}-error`} role="alert" className="error">
                    {error}
                </p>
            )}
            <p id={`${id}-hint`} className="mt-1.5 text-xs text-fg-muted">
                {hint}
            </p>
        </div>
    );
}

/** Two fields on each line, with lines added and taken away. The last one stays. */
function Pairs<T>({
    known,
    most,
    noun,
    hint,
    error,
    children,
}: {
    known: T[];
    most: number;
    /** What one line is, for its buttons: "user". */
    noun: string;
    hint: string;
    error?: string;
    children: (index: number, row: T | undefined) => ReactNode;
}) {
    const [rows, setRows] = useState(() => (known.length > 0 ? known : [undefined]).map((row, key) => ({ key, row })));
    const next = useRef(rows.length);
    const list = useRef<HTMLDivElement>(null);

    return (
        <div ref={list} className="space-y-3">
            {rows.map(({ key, row }, index) => (
                <div key={key} role="group" aria-label={`${noun} ${index + 1}`} className="flex items-start gap-2">
                    <div className="grid min-w-0 flex-1 gap-3 sm:grid-cols-2">{children(index, row)}</div>
                    {rows.length > 1 && (
                        <button
                            type="button"
                            aria-label={`Remove ${noun} ${index + 1}`}
                            className="tap mt-7.5 size-9 shrink-0 justify-center text-fg-muted hover:bg-hover hover:text-fg"
                            onClick={() => {
                                setRows(rows.filter((other) => other.key !== key));
                                // This button goes, so the keyboard moves to what is left.
                                list.current?.querySelector<HTMLElement>('[data-add]')?.focus();
                            }}
                        >
                            <Icon name="close" size={16} />
                        </button>
                    )}
                </div>
            ))}
            {error && (
                <p role="alert" className="error">
                    {error}
                </p>
            )}
            <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                <Button
                    type="button"
                    variant="ghost"
                    icon="add"
                    data-add
                    disabled={rows.length >= most}
                    onClick={() => setRows([...rows, { key: next.current++, row: undefined }])}
                >
                    Add a {noun}
                </Button>
                <p className="min-w-0 flex-1 basis-48 text-xs text-fg-muted">{hint}</p>
            </div>
        </div>
    );
}

function Logins({ known, errors }: { known: { name: string }[]; errors: Errors }) {
    return (
        <Pairs
            known={known}
            most={20}
            noun="user"
            hint="At least 8 characters. The hub keeps only a hash, so nobody can look a password up later."
            error={errors.users}
        >
            {(index, user) => (
                <>
                    <Was field={`users[${index}]`} name={user?.name} />
                    <Field
                        label="User"
                        name={`users[${index}][name]`}
                        placeholder="anna"
                        maxLength={60}
                        autoCapitalize="none"
                        autoComplete="off"
                        spellCheck={false}
                        defaultValue={user?.name}
                        error={errors[`users.${index}.name`]}
                    />
                    <Field
                        label={user ? 'Password (empty keeps it)' : 'Password'}
                        name={`users[${index}][password]`}
                        type="password"
                        autoComplete="new-password"
                        error={errors[`users.${index}.password`]}
                    />
                </>
            )}
        </Pairs>
    );
}

/** The name a line had before, so that what the page wasn't shown stays with it under another one. */
const Was = ({ field, name }: { field: string; name?: string }) =>
    name && <input type="hidden" name={`${field}[was]`} value={name} />;

function Headers({ known, secret, errors }: { known: KnownHeader[]; secret: boolean; errors: Errors }) {
    return (
        <Pairs
            known={known}
            most={20}
            noun="header"
            hint={
                secret
                    ? 'The hub doesn’t show a value again: it is often a key. A new header without one is taken off the request.'
                    : 'An empty value takes the header away.'
            }
            error={errors.headers}
        >
            {(index, header) => (
                <>
                    {secret && <Was field={`headers[${index}]`} name={header?.name} />}
                    <Field
                        label="Header"
                        name={`headers[${index}][name]`}
                        className="input font-mono"
                        placeholder="X-Robots-Tag"
                        autoCapitalize="none"
                        autoComplete="off"
                        spellCheck={false}
                        defaultValue={header?.name}
                        error={errors[`headers.${index}.name`]}
                    />
                    <HeaderValue index={index} header={header} error={errors[`headers.${index}.value`]} />
                </>
            )}
        </Pairs>
    );
}

/** One the hub has but doesn't show stays when it is left empty, so taking the header off is a tick of its own. */
function HeaderValue({ index, header, error }: { index: number; header?: KnownHeader; error?: string }) {
    const [removed, setRemoved] = useState(false);
    const isKept = header?.has_value ?? false;

    return (
        <div className="space-y-2">
            <Field
                label={isKept ? 'Value (empty keeps it)' : 'Value'}
                name={`headers[${index}][value]`}
                className="input font-mono"
                placeholder={isKept ? undefined : 'noindex'}
                autoCapitalize="none"
                autoComplete="off"
                spellCheck={false}
                defaultValue={header?.value}
                disabled={removed}
                error={error}
            />
            {isKept && (
                <label className="tap-line flex items-center gap-2 text-sm">
                    <Checkbox
                        name={`headers[${index}][removed]`}
                        value="1"
                        checked={removed}
                        onCheckedChange={(on) => setRemoved(on)}
                    />
                    Take it off the request
                </label>
            )}
        </div>
    );
}
