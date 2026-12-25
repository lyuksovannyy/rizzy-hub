import { useState } from 'react';

import Field from '@/components/Field';
import Icon from '@/components/ui/Icon';
import type { AdminDefaults } from '@/types/sso';

/** The admin account typed for Authentik, with live password checks. */
export default function AdminFields({ admin, errors }: { admin: AdminDefaults; errors: Record<string, string> }) {
    const [password, setPassword] = useState('');
    const [confirmation, setConfirmation] = useState('');
    const checks = [
        { ok: password.length >= 8, label: 'At least 8 characters' },
        { ok: password !== '' && password === confirmation, label: 'Both passwords match' },
    ];

    return (
        <fieldset className="space-y-3">
            <legend className="mb-3 text-sm font-medium">Your admin account in Authentik</legend>
            <div className="grid gap-3 sm:grid-cols-2">
                <Field label="Name" name="name" defaultValue={admin.name} maxLength={150} error={errors.name} />
                <Field
                    label="Username"
                    name="username"
                    defaultValue={admin.username}
                    maxLength={150}
                    autoComplete="off"
                    error={errors.username}
                />
            </div>
            <Field label="Email" name="email" type="email" defaultValue={admin.email} error={errors.email} />
            <div className="grid gap-3 sm:grid-cols-2">
                <Field
                    label="Password"
                    name="password"
                    type="password"
                    autoComplete="new-password"
                    value={password}
                    onChange={(event) => setPassword(event.target.value)}
                    error={errors.password}
                />
                <Field
                    label="Confirm password"
                    name="password_confirmation"
                    type="password"
                    autoComplete="new-password"
                    value={confirmation}
                    onChange={(event) => setConfirmation(event.target.value)}
                />
            </div>
            <ul className="flex flex-wrap gap-x-4 gap-y-1 text-xs" aria-live="polite">
                {checks.map((check) => (
                    <li
                        key={check.label}
                        className={`flex items-center gap-1 transition-colors duration-[var(--motion-fast)] ${check.ok ? 'text-success' : 'text-fg-muted'}`}
                    >
                        <Icon name={check.ok ? 'check' : 'info'} size={12} />
                        {check.label}
                    </li>
                ))}
            </ul>
        </fieldset>
    );
}
