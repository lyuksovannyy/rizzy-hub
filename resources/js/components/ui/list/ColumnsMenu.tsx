import Icon from '@/components/ui/Icon';
import Menu, { MenuCheck, MenuChoice, MenuHeading, MenuItem, MenuSeparator } from '@/components/ui/Menu';
import type { Column, View } from '@/components/ui/list/types';
import { cn } from '@/lib/utils';

const viewLabels: Record<View, string> = { table: 'Table', rows: 'Rows', cards: 'Grid' };

/** What the menu needs, wherever its button stands. */
export interface ColumnChoice<T> {
    columns: Column<T>[];
    isShown: (column: Column<T>) => boolean;
    /** Hidden for now, because the group's name already says it. */
    repeated: (column: Column<T>) => boolean;
    /** Moved to the row's details for now, because the table is too narrow. */
    tucked: (column: Column<T>) => boolean;
    onShow: (column: Column<T>, shown: boolean) => void;
    customised: boolean;
    onReset: () => void;
    views: View[];
    view: View;
    onView: (view: View) => void;
    /** Whether there are columns to choose from: some start hidden, and the list is long enough to compare rows. */
    pickable: boolean;
    /** The cards that are shown draw what the page chose, so the columns change nothing in them. */
    fixed: boolean;
}

/** Which columns a list shows and, when it has several, in which form. */
export default function ColumnsMenu<T>({
    columns,
    isShown,
    repeated,
    tucked,
    onShow,
    customised,
    onReset,
    views,
    view,
    onView,
    pickable,
    fixed,
    compact = false,
}: ColumnChoice<T> & { compact?: boolean }) {
    const several = views.length > 1;
    const choosable = pickable && !fixed;
    const text = several ? 'View' : 'Columns';
    const hint = (column: Column<T>) => {
        if (column.visibility === 'required') return 'Always shown';
        if (repeated(column)) return 'In the group name';
        return tucked(column) ? "No room, see the row's details" : undefined;
    };

    return (
        <Menu
            label={several && choosable ? 'View and columns' : text}
            align="start"
            className={compact ? 'min-w-11 px-3' : undefined}
            trigger={
                <>
                    <Icon name="columns" />
                    <span className={cn(compact && 'sr-only')}>{text}</span>
                </>
            }
        >
            {() => (
                <>
                    {several && (
                        <MenuChoice
                            label="View"
                            value={view}
                            options={views.map((value) => ({ value, label: viewLabels[value] }))}
                            onChange={onView}
                        />
                    )}
                    {several && choosable && <MenuSeparator />}
                    {choosable && (
                        <>
                            <MenuHeading>Columns</MenuHeading>
                            {columns.map((column) => (
                                <MenuCheck
                                    key={column.id}
                                    checked={isShown(column)}
                                    disabled={column.visibility === 'required' || repeated(column)}
                                    hint={hint(column)}
                                    onChange={(shown) => onShow(column, shown)}
                                >
                                    {column.label}
                                </MenuCheck>
                            ))}
                            <MenuSeparator />
                            <MenuItem disabled={!customised} onSelect={onReset}>
                                Reset columns
                            </MenuItem>
                        </>
                    )}
                </>
            )}
        </Menu>
    );
}
