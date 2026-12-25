import { usePoll } from '@inertiajs/react';
import { useEffect } from 'react';

import Status from '@/components/ui/Status';
import type {
    AppCategory,
    AppInstall,
    CatalogApp,
    Machine,
    OpenRegistration,
    SignInState,
    SignOn,
    Topology,
} from '@/types/apps';

export const categoryLabel: Record<AppCategory, string> = { development: 'Development', operations: 'Operations' };

/** The placement rule in plain words. */
export const ruleLabel: Record<Topology, string> = {
    single: 'One per hub',
    per_server: 'One per server',
    core_with_outposts: 'One core, outposts on other servers',
};

export const signOnLabel: Record<SignOn, string> = {
    provider: 'Is the sign-in for other apps',
    oidc: 'Can sign in through Authentik',
    guard: 'Authentik can guard its domain',
};

export const registrationTitle = (registration: OpenRegistration) =>
    registration.certain ? 'Registration is open' : 'Registration may be open';

/** Where an app is looked after: a page of its own, or its page in the catalog. */
export const homeOf = (app: CatalogApp) => app.page ?? `/apps/${app.key}`;

/** Its page in the catalog; Authentik's is the Single sign-on page. */
export const detailOf = (app: CatalogApp) => (app.sign_on === 'provider' ? homeOf(app) : `/apps/${app.key}`);

/** Why the app can't be installed anywhere now, or null when some machine can take it. */
export function installBlocked(app: CatalogApp): string | null {
    if (app.blocked) return app.blocked;

    return app.hosts.some((host) => !host.reason) ? null : 'No machine can take it right now.';
}

const moving = (install: AppInstall) => ['deploying', 'removing'].includes(install.status);

/** Follows installs that are starting or going away, by asking for the `prop` that holds them. */
export function useFollowInstalls(installs: AppInstall[], prop: string) {
    const active = installs.some(moving);
    const { start, stop } = usePoll(3000, { only: [prop] }, { autoStart: false });

    useEffect(() => {
        if (active) start();
        else stop();
    }, [active, start, stop]);
}

export function MachineName({ machine }: { machine: Machine }) {
    return (
        <span className="wrap-anywhere">
            {machine.name}
            {machine.local && machine.server && <span className="text-fg-muted"> (this machine)</span>}
        </span>
    );
}

/** The same as words, for searching and sorting. */
export function signInText(signIn: SignInState): string {
    switch (signIn.state) {
        case 'own':
            return 'Its own sign-in';
        case 'connected':
            return `Through ${signIn.through}`;
        case 'guarded':
            return signIn.through ? `Guarded by ${signIn.through}` : 'Closed: its Authentik is gone';
        case 'stranded':
            return 'Its Authentik is gone';
        case 'setup':
            return 'Setup';
    }
}

export function SignIn({ signIn }: { signIn: SignInState }) {
    if (signIn.state === 'setup') {
        return (
            <span className="inline-flex flex-wrap items-center gap-x-2">
                Setup <Status value={signIn.setup} />
            </span>
        );
    }
    if (signIn.state === 'stranded' || (signIn.state === 'guarded' && !signIn.through)) {
        return <Status value="needs-attention" detail={signInText(signIn)} />;
    }

    return <span className={signIn.state === 'own' ? 'text-fg-muted' : undefined}>{signInText(signIn)}</span>;
}
