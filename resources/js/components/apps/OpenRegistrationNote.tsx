import { registrationTitle } from '@/components/apps/parts';
import Button from '@/components/ui/Button';
import Icon from '@/components/ui/Icon';
import type { AppInstall } from '@/types/apps';

/** Says that strangers can make themselves an account in a copy, and how to stop that. */
export default function OpenRegistrationNote({ install }: { install: AppInstall }) {
    const open = install.open_registration;
    if (!open) return null;

    return (
        <section className="card flex flex-wrap items-start gap-3 border-warning/40 text-sm">
            <div className="min-w-0 max-w-prose flex-1 basis-72 space-y-1">
                <h2 className="flex items-center gap-2 text-base font-medium">
                    <Icon name="warning" size={16} className="shrink-0 text-warning" />
                    {registrationTitle(open)}
                </h2>
                <p>
                    {open.certain
                        ? `Anyone who can open ${install.name} can make an account in it.`
                        : `The Compose file of ${install.name} doesn't say. Unless its own settings close registration, anyone who can open it can make an account in it.`}
                </p>
                <p className="text-fg-muted">
                    If nobody has an account yet, make yours first: the first one becomes the admin. Then put{' '}
                    <code className="wrap-anywhere">{open.setting}</code> in its{' '}
                    {open.place === 'environment' ? 'environment' : 'Compose file'} and redeploy it.
                </p>
            </div>
            <Button variant="ghost" className="sm:ml-auto" href={`/services/${install.uuid}?tab=compose`}>
                {open.place === 'environment' ? 'Open the environment' : 'Open the Compose file'}
            </Button>
        </section>
    );
}
