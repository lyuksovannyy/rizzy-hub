import { useForm, usePage } from '@inertiajs/react';
import { useEffect, useMemo } from 'react';
import type { ReactNode } from 'react';

import SettingsTabs from '@/components/SettingsTabs';
import Button from '@/components/ui/Button';
import Icon from '@/components/ui/Icon';
import Menu, { MenuItem } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import Segmented from '@/components/ui/Segmented';
import AppLayout from '@/layouts/AppLayout';
import { applyAppearance, fontStacks, iconStyles, radii } from '@/lib/appearance';
import { accentColors, presets } from '@/lib/colors';
import type { SharedAppearance, SharedProps } from '@/types';

const fontLabels: Record<string, string> = {
    geist: 'Geist',
    system: 'System',
    rounded: 'Rounded',
    serif: 'Serif',
    mono: 'Monospace',
};

interface Fields {
    panel_name: string;
    theme: SharedAppearance['theme'];
    accent: string;
    radius: SharedAppearance['radius'];
    font: string;
    icon_style: SharedAppearance['iconStyle'];
    background_dim: number;
    background: File | null;
    remove_background: boolean;
    favicon: File | null;
    remove_favicon: boolean;
}

export default function AppearanceEdit({ accents }: { accents: string[] }) {
    const saved = usePage<SharedProps>().props.appearance;
    const form = useForm<Fields>({
        panel_name: saved.panelName ?? '',
        theme: saved.theme,
        accent: saved.accent,
        radius: saved.radius,
        font: saved.font,
        icon_style: saved.iconStyle,
        background_dim: saved.background?.dim ?? 70,
        background: null,
        remove_background: false,
        favicon: null,
        remove_favicon: false,
    });
    const { data, setData, errors, processing } = form;
    const customFont = !(data.font in fontStacks);
    const accentAdjusted = data.accent.startsWith('#') && accentColors(data.accent).adjusted;
    const restoreDefaults = () =>
        setData({
            ...data,
            panel_name: '',
            theme: 'system',
            accent: 'emerald',
            radius: 'medium',
            font: 'geist',
            icon_style: 'normal',
            background_dim: 70,
            background: null,
            remove_background: saved.background !== null,
            favicon: null,
            remove_favicon: saved.favicon !== null,
        });

    // Preview every change live; leaving the page puts the saved look back via the layout.
    useEffect(() => {
        applyAppearance({
            ...saved,
            theme: data.theme,
            accent: data.accent,
            radius: data.radius,
            font: data.font.trim() === '' ? 'geist' : data.font,
            iconStyle: data.icon_style,
        });
        document.documentElement.style.setProperty('--bg-dim', String(data.background_dim / 100));
    }, [saved, data.theme, data.accent, data.radius, data.font, data.icon_style, data.background_dim]);
    useEffect(
        () => () => {
            document.documentElement.style.removeProperty('--bg-dim');
        },
        [],
    );

    // The bar goes with the changes, and must not take the focus along.
    const toPage = () => document.getElementById('main')?.focus({ preventScroll: true });
    const save = () =>
        form.put('/appearance', {
            forceFormData: true,
            preserveScroll: true,
            onSuccess: () => {
                form.setData({ ...form.data, background: null, favicon: null });
                toPage();
            },
        });
    const undo = () => {
        form.reset();
        toPage();
    };

    return (
        <AppLayout title="Appearance">
            <PageHeader
                icon="settings"
                title="Appearance"
                description="How the panel looks, for everyone who signs in here."
                actions={
                    <Menu label="Appearance actions">
                        {() => (
                            <MenuItem icon="back" disabled={processing} onSelect={restoreDefaults}>
                                Restore defaults
                            </MenuItem>
                        )}
                    </Menu>
                }
            />
            <SettingsTabs />

            <div className="grid gap-6 lg:grid-cols-2">
                <Section title="Theme">
                    <Segmented
                        label="Theme"
                        value={data.theme}
                        onChange={(theme) => setData('theme', theme)}
                        options={[
                            {
                                value: 'dark',
                                label: (
                                    <>
                                        <Icon name="dark" /> Dark
                                    </>
                                ),
                            },
                            {
                                value: 'light',
                                label: (
                                    <>
                                        <Icon name="light" /> Light
                                    </>
                                ),
                            },
                            {
                                value: 'system',
                                label: (
                                    <>
                                        <Icon name="system" /> System
                                    </>
                                ),
                            },
                        ]}
                    />
                </Section>

                <Section title="Accent colour" error={errors.accent}>
                    <div className="flex flex-wrap items-center gap-2">
                        {accents.map((accent) => (
                            <button
                                key={accent}
                                type="button"
                                title={accent}
                                aria-label={`Accent ${accent}`}
                                aria-pressed={data.accent === accent}
                                onClick={() => setData('accent', accent)}
                                className={`size-8 rounded-full border-2 pointer-coarse:size-11 ${data.accent === accent ? 'border-fg' : 'border-transparent hover:border-line-strong'}`}
                                style={{ background: presets[accent] }}
                            />
                        ))}
                        <label
                            className={`flex items-center gap-2 rounded-full border-2 py-0.5 pr-3 pl-0.5 text-sm pointer-coarse:min-h-11 pointer-coarse:pl-2 ${data.accent.startsWith('#') ? 'border-fg' : 'border-line-strong'}`}
                        >
                            <input
                                type="color"
                                aria-label="Custom accent colour"
                                value={data.accent.startsWith('#') ? data.accent : (presets[data.accent] ?? '#10b981')}
                                onChange={(event) => setData('accent', event.target.value)}
                                className="h-7 w-7 cursor-pointer rounded-full border-0 bg-transparent p-0"
                            />
                            Custom
                        </label>
                    </div>
                    {accentAdjusted && (
                        <p className="text-xs text-fg-muted">
                            This colour is close to the page or text colour, so buttons and links use a slightly darker
                            or lighter shade of it to stay readable.
                        </p>
                    )}
                </Section>

                <Section title="Corners">
                    <Segmented
                        label="Corners"
                        value={data.radius}
                        onChange={(radius) => setData('radius', radius)}
                        options={radii.map((radius) => ({
                            value: radius,
                            label: <span className="capitalize">{radius}</span>,
                        }))}
                    />
                </Section>

                <Section title="Font" titleId="font-title" error={errors.font}>
                    <div className="flex flex-wrap items-center gap-2">
                        <select
                            className="input w-auto"
                            aria-labelledby="font-title"
                            value={customFont ? 'custom' : data.font}
                            onChange={(event) =>
                                setData('font', event.target.value === 'custom' ? '' : event.target.value)
                            }
                        >
                            {Object.keys(fontStacks).map((font) => (
                                <option key={font} value={font}>
                                    {fontLabels[font] ?? font}
                                </option>
                            ))}
                            <option value="custom">Installed font…</option>
                        </select>
                        {customFont && (
                            <input
                                className="input min-w-0 flex-1"
                                aria-label="Installed font name"
                                aria-describedby="font-help"
                                placeholder="Inter"
                                value={data.font}
                                maxLength={40}
                                onChange={(event) => setData('font', event.target.value)}
                            />
                        )}
                    </div>
                    {customFont && (
                        <p id="font-help" className="text-xs text-fg-muted">
                            Uses a font installed on the computer viewing the panel; others fall back to the system
                            font.
                        </p>
                    )}
                </Section>

                <Section title="Icons">
                    <Segmented
                        label="Icon style"
                        value={data.icon_style}
                        onChange={(style) => setData('icon_style', style)}
                        options={iconStyles.map((style) => ({
                            value: style,
                            label: <span className="capitalize">{style}</span>,
                        }))}
                    />
                    <div className="flex gap-3 text-fg-muted">
                        {(['home', 'projects', 'servers', 'backups', 'settings', 'search'] as const).map((name) => (
                            <Icon key={name} name={name} size={20} />
                        ))}
                    </div>
                </Section>

                <Section title="Panel name" titleId="panel-name-title" error={errors.panel_name}>
                    <input
                        className="input"
                        aria-labelledby="panel-name-title"
                        aria-describedby="panel-name-help"
                        placeholder="Rizzy Hub"
                        maxLength={40}
                        value={data.panel_name}
                        onChange={(event) => setData('panel_name', event.target.value)}
                    />
                    <p id="panel-name-help" className="text-xs text-fg-muted">
                        Shown in the sidebar, on the sign-in page and in tab titles.
                    </p>
                </Section>

                <Section title="Favicon" error={errors.favicon}>
                    <FilePicker
                        accept="image/png,image/x-icon,image/webp,image/gif,image/jpeg"
                        current={saved.favicon && !data.remove_favicon ? saved.favicon : null}
                        file={data.favicon}
                        onFile={(file) => setData({ ...data, favicon: file, remove_favicon: false })}
                        onRemove={() => setData({ ...data, favicon: null, remove_favicon: true })}
                        hint="PNG, ICO, WebP, GIF or JPEG, up to 512 KB."
                        preview={(url) => <img src={url} alt="" className="h-8 w-8 rounded object-contain" />}
                    />
                </Section>

                <Section title="Background" error={errors.background}>
                    <p className="text-xs text-fg-muted">
                        Off by default. An image or a short looping video behind the pages; a video costs battery and
                        stays paused when your system asks for reduced motion.
                    </p>
                    <FilePicker
                        accept="image/jpeg,image/png,image/webp,image/gif,video/mp4,video/webm"
                        current={saved.background && !data.remove_background ? saved.background.url : null}
                        file={data.background}
                        onFile={(file) => setData({ ...data, background: file, remove_background: false })}
                        onRemove={() => setData({ ...data, background: null, remove_background: true })}
                        hint="JPEG, PNG, WebP, GIF, MP4 or WebM, up to 50 MB."
                        preview={(url, video) =>
                            video ? (
                                <video src={url} muted className="h-16 w-28 rounded object-cover" />
                            ) : (
                                <img src={url} alt="" className="h-16 w-28 rounded object-cover" />
                            )
                        }
                        isVideo={saved.background?.kind === 'video'}
                    />
                    <label className="block space-y-1">
                        <span className="label">Dim the background · {data.background_dim}%</span>
                        <input
                            type="range"
                            min={40}
                            max={90}
                            step={5}
                            value={data.background_dim}
                            onChange={(event) => setData('background_dim', Number(event.target.value))}
                            className="w-full accent-[var(--accent)]"
                        />
                    </label>
                </Section>
            </div>
            {form.isDirty && (
                <div className="sticky bottom-4 z-10 flex animate-fade items-center gap-2 rounded-2xl border border-line-strong bg-popover px-4 py-3 shadow-overlay backdrop-blur-lg">
                    <p role="status" className="min-w-0 flex-1 text-sm">
                        A preview, not saved yet
                    </p>
                    <Button type="button" variant="ghost" onClick={undo} disabled={processing}>
                        Undo changes
                    </Button>
                    <Button type="button" icon="check" onClick={save} disabled={processing}>
                        {processing ? 'Saving…' : 'Save'}
                    </Button>
                </div>
            )}
        </AppLayout>
    );
}

function Section({
    title,
    titleId,
    error,
    children,
}: {
    title: string;
    /** For a control that has no label of its own. */
    titleId?: string;
    error?: string;
    children: ReactNode;
}) {
    return (
        <section className="card min-w-0 space-y-3">
            <h2 id={titleId} className="text-base font-medium">
                {title}
            </h2>
            {children}
            {error && <p className="error">{error}</p>}
        </section>
    );
}

function FilePicker({
    accept,
    current,
    file,
    onFile,
    onRemove,
    hint,
    preview,
    isVideo = false,
}: {
    accept: string;
    current: string | null;
    file: File | null;
    onFile: (file: File | null) => void;
    onRemove: () => void;
    hint: string;
    preview: (url: string, video: boolean) => ReactNode;
    isVideo?: boolean;
}) {
    const local = useMemo(() => (file ? URL.createObjectURL(file) : null), [file]);
    useEffect(() => () => (local ? URL.revokeObjectURL(local) : undefined), [local]);
    const shown = local ?? current;
    const video = file ? file.type.startsWith('video/') : isVideo;

    return (
        <div className="flex flex-wrap items-center gap-3">
            {shown && preview(shown, video)}
            <label className="btn-ghost cursor-pointer">
                <Icon name="add" />
                {shown ? 'Replace' : 'Choose file'}
                <input
                    type="file"
                    accept={accept}
                    className="sr-only"
                    onChange={(event) => onFile(event.target.files?.[0] ?? null)}
                />
            </label>
            {shown && (
                <Button type="button" variant="danger" icon="delete" onClick={onRemove}>
                    Remove
                </Button>
            )}
            <p className="w-full text-xs text-fg-muted">{file ? `${file.name} will be saved.` : hint}</p>
        </div>
    );
}
