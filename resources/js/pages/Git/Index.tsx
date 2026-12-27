import { useState } from 'react';

import AccountList from '@/components/git/AccountList';
import ProviderDialog from '@/components/git/ProviderDialog';
import type { KindOption } from '@/components/git/ProviderDialog';
import SettingsTabs from '@/components/SettingsTabs';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import type { GitAccountRow } from '@/types/inventories';

export default function GitIndex({ providers, kinds }: { providers: GitAccountRow[]; kinds: KindOption[] }) {
    const [connecting, setConnecting] = useState(false);
    const connect = (
        <Button type="button" icon="add" onClick={() => setConnecting(true)}>
            Connect account
        </Button>
    );

    return (
        <AppLayout title="Git accounts">
            <PageHeader
                icon="settings"
                title="Git accounts"
                description="Accounts the hub deploys from. A push to a connected repository redeploys its service."
                actions={providers.length > 0 && connect}
            />
            <SettingsTabs />
            <AccountList
                accounts={providers}
                kinds={kinds}
                empty={
                    <EmptyState icon="git" title="No Git account connected">
                        <p>Connect one, then pick a repository on a service&apos;s Compose tab.</p>
                        <div className="mt-4">{connect}</div>
                    </EmptyState>
                }
            />
            <ProviderDialog open={connecting} kinds={kinds} onClose={() => setConnecting(false)} />
        </AppLayout>
    );
}
