import type { Host } from '@/components/network/hosts';

/** An Authentik install that can stand in front of a host. */
export interface AuthentikInstall {
    uuid: string;
    name: string;
    project: string | null;
    /** Why nothing new can be connected to it. */
    blocked: string | null;
}

export type OwnKind =
    | 'ip_allow'
    | 'basic_auth'
    | 'rate_limit'
    | 'redirect'
    | 'strip_prefix'
    | 'request_headers'
    | 'response_headers';
export type MiddlewareKind = OwnKind | 'security-headers' | 'compress';

/** One that a host has, as its list row says it. */
export interface PickedMiddleware {
    /** Its UUID, or `builtin:` and the key of a built-in one. */
    value: string;
    name: string;
    kind: MiddlewareKind;
    /** Its options can't be used any more: a rule about who gets in keeps the host closed then. */
    readable: boolean;
}

/** One that a form can put in front of a host. */
export interface MiddlewareChoice {
    value: string;
    name: string;
    kind: MiddlewareKind;
    /** What it does; null when its options can't be read. */
    summary: string | null;
    /** It goes by the visitor's address, which Cloudflare hides. */
    needs_visitors: boolean;
}

/** `GET /middleware-choices`. */
export interface MiddlewareChoices {
    installs: AuthentikInstall[];
    middlewares: MiddlewareChoice[];
}

export const kindLabel: Record<MiddlewareKind, string> = {
    ip_allow: 'IP allow list',
    basic_auth: 'Password',
    rate_limit: 'Rate limit',
    redirect: 'Redirect',
    strip_prefix: 'Strip a path',
    request_headers: 'Request headers',
    response_headers: 'Response headers',
    'security-headers': 'Response headers',
    compress: 'Compression',
};

export type MiddlewareGroup = 'access' | 'traffic' | 'paths' | 'headers';

export const groupLabel: Record<MiddlewareGroup, string> = {
    access: 'Access',
    traffic: 'Traffic',
    paths: 'Paths',
    headers: 'Headers',
};

export const groupOf: Record<MiddlewareKind, MiddlewareGroup> = {
    ip_allow: 'access',
    basic_auth: 'access',
    rate_limit: 'traffic',
    compress: 'traffic',
    redirect: 'paths',
    strip_prefix: 'paths',
    request_headers: 'headers',
    response_headers: 'headers',
    'security-headers': 'headers',
};

/** The sign-in is to stay closed, because the Authentik that asked is gone. */
export const GONE = 'gone';

/** Whose sign-in a host has: an install's UUID, `GONE`, or nothing. */
export const signInOf = (host: Host | undefined): string =>
    !host || (host.guard === 'open' && !host.authentik) ? '' : (host.authentik ?? GONE);

/** Why a middleware can't be ticked beside what is chosen already. The hub refuses the same. */
export function whyNot(
    choice: MiddlewareChoice,
    { picked, signIn, proxied }: { picked: MiddlewareChoice[]; signIn: string; proxied: boolean },
): string | null {
    if (choice.summary === null) return 'Its options can’t be read any more. Save it again under Middlewares.';
    if (choice.kind === 'basic_auth') {
        if (signIn) return 'Not together with the Authentik sign-in.';
        const other = picked.find(({ kind, value }) => kind === 'basic_auth' && value !== choice.value);
        if (other) return `Not together with ${other.name}: one password is enough, and it can hold several users.`;
    }
    if (choice.needs_visitors && proxied) return 'Behind Cloudflare the proxy sees only Cloudflare’s addresses.';
    return null;
}

/** The picks once `fresh` ones were made beside the form: only those that can stand beside the rest are ticked. */
export function pickedWith(
    fresh: MiddlewareChoice[],
    { all, picked, signIn, proxied }: { all: MiddlewareChoice[]; picked: string[]; signIn: string; proxied: boolean },
): string[] {
    return fresh.reduce((now, choice) => {
        const beside = all.filter(({ value }) => now.includes(value));
        return whyNot(choice, { picked: beside, signIn, proxied }) ? now : [...now, choice.value];
    }, picked);
}

/** What a form sends about them. What wasn't changed is left out, and then the hub leaves it alone. */
export function changesOf(
    host: Host | undefined,
    { picked, signIn }: { picked: string[]; signIn: string },
): { middlewares?: string[]; authentik?: string } {
    const before = host?.middlewares.map(({ value }) => value) ?? [];
    const same = before.length === picked.length && before.every((value) => picked.includes(value));

    return {
        ...(!same && { middlewares: picked }),
        ...(signIn !== signInOf(host) && signIn !== GONE && { authentik: signIn }),
    };
}
