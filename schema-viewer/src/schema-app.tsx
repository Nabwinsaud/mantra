import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  Background,
  BackgroundVariant,
  Controls,
  MiniMap,
  ReactFlow,
  ReactFlowProvider,
  applyNodeChanges,
  useNodesInitialized,
  useReactFlow,
  type NodeChange,
} from '@xyflow/react';
import {
  ArrowLeft,
  ArrowRight,
  Check,
  ChevronDown,
  Copy,
  Crosshair,
  Database,
  Download,
  Eye,
  EyeOff,
  KeyRound,
  Link2,
  LoaderCircle,
  Moon,
  PanelLeft,
  PanelLeftClose,
  RefreshCw,
  Scan,
  Search,
  Sun,
  Table2,
  X,
} from 'lucide-react';
import type { DiagramRelationship, DiagramTable, SchemaDiagram } from './types';
import {
  layoutDiagram,
  relationId,
  schemaColors,
  tableStats,
  type Density,
  type DiagramNode,
  type RelationshipEdge as RelationshipEdgeType,
  type TableNode,
} from './layout';
import { GroupNodeView, TableNodeView, compactNumber, shortType } from './nodes';
import { RelationshipEdge } from './relationship-edge';
import { copyText, download, quoteIdentifier, toMermaid } from './export';

const nodeTypes = { databaseTable: TableNodeView, schemaGroup: GroupNodeView };
const edgeTypes = { relationship: RelationshipEdge };
type Theme = 'dark' | 'light';

/** Leaves room for the floating toolbar so fitted diagrams are never hidden beneath it. */
const FIT_PADDING = { top: '64px', right: '24px', bottom: '24px', left: '24px' } as const;

const isTyping = () => {
  const element = document.activeElement;
  return element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement;
};

function tableMatches(table: DiagramTable, query: string) {
  if (!query) return true;
  if (`${table.schema}.${table.name}`.toLocaleLowerCase().includes(query)) return true;
  return table.columns.some((column) =>
    `${column.name} ${column.data_type}`.toLocaleLowerCase().includes(query),
  );
}

function SchemaCanvas({
  diagram,
  reload,
  reloading,
  theme,
  toggleTheme,
}: {
  diagram: SchemaDiagram;
  reload: () => void;
  reloading: boolean;
  theme: Theme;
  toggleTheme: () => void;
}) {
  const { fitView } = useReactFlow();
  const [nodes, setNodes] = useState<DiagramNode[]>([]);
  const [edges, setEdges] = useState<RelationshipEdgeType[]>([]);
  const [density, setDensity] = useState<Density>(() => (diagram.tables.length > 16 ? 'keys' : 'full'));
  const [hiddenSchemas, setHiddenSchemas] = useState<Set<string>>(new Set());
  const [query, setQuery] = useState('');
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [hoveredEdge, setHoveredEdge] = useState<string | null>(null);
  const [focusRelated, setFocusRelated] = useState(false);
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [layoutBusy, setLayoutBusy] = useState(true);
  const [exportOpen, setExportOpen] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const pendingFit = useRef(true);
  const layoutPositions = useRef(new Map<string, { x: number; y: number }>());
  const nodesInitialized = useNodesInitialized();

  const schemas = useMemo(
    () => [...new Set(diagram.tables.map((table) => table.schema))].sort(),
    [diagram.tables],
  );
  const colors = useMemo(() => schemaColors(schemas), [schemas]);
  const stats = useMemo(() => tableStats(diagram), [diagram]);
  const tablesById = useMemo(
    () => new Map(diagram.tables.map((table) => [relationId(table.schema, table.name), table])),
    [diagram.tables],
  );
  const normalizedQuery = query.trim().toLocaleLowerCase();

  const notify = useCallback((message: string) => {
    setToast(message);
    window.setTimeout(() => setToast((current) => (current === message ? null : current)), 1800);
  }, []);

  // "Related only" lays out just the selected table and its direct neighbours.
  const focusKey = useMemo(() => {
    if (!focusRelated || !selectedId) return '';
    const related = new Set([selectedId]);
    for (const relationship of diagram.relationships) {
      const child = relationId(relationship.source_schema, relationship.source_table);
      const parent = relationId(relationship.target_schema, relationship.target_table);
      if (child === selectedId) related.add(parent);
      if (parent === selectedId) related.add(child);
    }
    return [...related].sort().join('\n');
  }, [diagram.relationships, focusRelated, selectedId]);

  useEffect(() => {
    let cancelled = false;
    setLayoutBusy(true);
    const aspect = Math.max(0.8, Math.min(2.4, (window.innerWidth - 280) / window.innerHeight));
    const onlyTables = focusKey ? new Set(focusKey.split('\n')) : undefined;
    void layoutDiagram(diagram, density, hiddenSchemas, colors, aspect, onlyTables).then((layout) => {
      if (cancelled) return;
      layoutPositions.current = new Map(layout.nodes.map((node) => [node.id, node.position]));
      setNodes(layout.nodes);
      setEdges(layout.edges);
      setLayoutBusy(false);
      pendingFit.current = true;
    });
    return () => {
      cancelled = true;
    };
  }, [colors, density, diagram, focusKey, hiddenSchemas]);

  useEffect(() => {
    if (!layoutBusy && nodesInitialized && pendingFit.current && nodes.length > 0) {
      pendingFit.current = false;
      const padding = selectedId ? { ...FIT_PADDING, right: '420px' as const } : FIT_PADDING;
      window.requestAnimationFrame(() => void fitView({ padding, duration: 300, maxZoom: 1.2 }));
    }
  }, [fitView, layoutBusy, nodes.length, nodesInitialized, selectedId]);

  // Nodes moved by dragging (or whose schema group moved) no longer match the computed routes.
  const movedNodes = useMemo(() => {
    const moved = new Set<string>();
    const byId = new Map(nodes.map((node) => [node.id, node]));
    const hasMoved = (id: string | undefined): boolean => {
      if (!id) return false;
      const node = byId.get(id);
      const original = layoutPositions.current.get(id);
      if (!node || !original) return false;
      return node.position.x !== original.x || node.position.y !== original.y || hasMoved(node.parentId);
    };
    for (const node of nodes) if (hasMoved(node.id)) moved.add(node.id);
    return moved;
  }, [nodes]);

  useEffect(() => {
    if (selectedId && !tablesById.has(selectedId)) setSelectedId(null);
  }, [selectedId, tablesById]);

  const neighbours = useMemo(() => {
    if (!selectedId) return null;
    const related = new Set([selectedId]);
    for (const edge of edges) {
      if (edge.source === selectedId) related.add(edge.target);
      if (edge.target === selectedId) related.add(edge.source);
    }
    return related;
  }, [edges, selectedId]);

  const matches = useMemo(() => {
    if (!normalizedQuery) return null;
    return new Set(
      diagram.tables
        .filter((table) => tableMatches(table, normalizedQuery))
        .map((table) => relationId(table.schema, table.name)),
    );
  }, [diagram.tables, normalizedQuery]);

  const displayNodes = useMemo(
    () =>
      nodes.map((node) => {
        if (node.type !== 'databaseTable') {
          const hasVisibleChild =
            !focusRelated ||
            !neighbours ||
            nodes.some((child) => child.parentId === node.id && neighbours.has(child.id));
          return { ...node, hidden: !hasVisibleChild };
        }
        const outsideFocus = Boolean(neighbours && !neighbours.has(node.id));
        const dimmed = outsideFocus || Boolean(matches && !matches.has(node.id));
        return {
          ...node,
          selected: node.id === selectedId,
          hidden: focusRelated && outsideFocus,
          data: { ...node.data, dimmed, matched: Boolean(matches?.has(node.id)) },
        } as TableNode;
      }),
    [focusRelated, matches, neighbours, nodes, selectedId],
  );

  const displayEdges = useMemo(
    () =>
      edges.map((edge) => {
        const touchesSelection = Boolean(
          selectedId && (edge.source === selectedId || edge.target === selectedId),
        );
        const highlighted = touchesSelection || edge.id === hoveredEdge;
        const dimmed =
          (Boolean(selectedId) && !touchesSelection) ||
          Boolean(matches && !(matches.has(edge.source) || matches.has(edge.target)));
        return {
          ...edge,
          zIndex: highlighted ? 3 : 1,
          hidden: focusRelated && Boolean(selectedId) && !touchesSelection,
          data: {
            ...edge.data!,
            route:
              movedNodes.has(edge.source) || movedNodes.has(edge.target) ? undefined : edge.data!.route,
            highlighted,
            hovered: edge.id === hoveredEdge,
            dimmed: dimmed && !highlighted,
          },
        };
      }),
    [edges, focusRelated, hoveredEdge, matches, movedNodes, selectedId],
  );

  const onNodesChange = useCallback(
    (changes: NodeChange<DiagramNode>[]) =>
      setNodes((current) =>
        applyNodeChanges(
          changes.filter((change) => change.type !== 'select'),
          current,
        ),
      ),
    [],
  );

  // The inspector covers the right 384px, so frame focused tables to its left.
  const selectedPanelPadding = '420px';
  const focusTable = useCallback(
    (id: string, zoom = true) => {
      setSelectedId(id);
      if (!zoom) return;
      const related = new Set([id]);
      for (const edge of edges) {
        if (edge.source === id) related.add(edge.target);
        if (edge.target === id) related.add(edge.source);
      }
      window.requestAnimationFrame(
        () =>
          void fitView({
            nodes: [...related].map((nodeId) => ({ id: nodeId })),
            padding: { top: '80px', right: selectedPanelPadding, bottom: '40px', left: '40px' },
            duration: 450,
            maxZoom: 1.15,
          }),
      );
    },
    [edges, fitView],
  );

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        if (isTyping()) {
          setQuery('');
          searchRef.current?.blur();
        } else if (selectedId) {
          setSelectedId(null);
          setFocusRelated(false);
        } else {
          setQuery('');
        }
        setExportOpen(false);
        return;
      }
      if (isTyping() || event.metaKey || event.ctrlKey || event.altKey) return;
      const actions: Record<string, () => void> = {
        '/': () => searchRef.current?.focus(),
        f: () => void fitView({ padding: FIT_PADDING, duration: 350 }),
        '1': () => setDensity('full'),
        '2': () => setDensity('keys'),
        '3': () => setDensity('compact'),
        r: () => selectedId && setFocusRelated((value) => !value),
        t: toggleTheme,
        b: () => setSidebarOpen((value) => !value),
      };
      const action = actions[event.key];
      if (action) {
        event.preventDefault();
        action();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [fitView, selectedId, toggleTheme]);

  const selectedTable = selectedId ? tablesById.get(selectedId) : undefined;
  const visibleTables = diagram.tables.filter(
    (table) => !hiddenSchemas.has(table.schema) && tableMatches(table, normalizedQuery),
  );

  const toggleSchema = (schema: string) =>
    setHiddenSchemas((current) => {
      const next = new Set(current);
      if (next.has(schema)) next.delete(schema);
      else if (schemas.length - next.size > 1) next.add(schema);
      return next;
    });

  const exportMermaid = async (mode: 'copy' | 'download') => {
    const source = toMermaid(diagram);
    setExportOpen(false);
    if (mode === 'download') {
      download(`${diagram.database}-schema.mmd`, source, 'text/plain');
      notify('Downloaded Mermaid diagram');
    } else {
      notify((await copyText(source)) ? 'Copied Mermaid ER diagram' : 'Copy failed');
    }
  };

  return (
    <div className={`schema-shell ${sidebarOpen ? '' : 'sidebar-closed'}`}>
      {sidebarOpen && (
        <aside className="sidebar">
          <div className="sidebar__brand">
            <div className="brand-mark">
              <Database size={16} />
            </div>
            <div>
              <span>Mantra schema</span>
              <strong title={diagram.database}>{diagram.database}</strong>
            </div>
            <button
              className="icon-button"
              onClick={() => setSidebarOpen(false)}
              title="Hide sidebar (b)"
              aria-label="Hide sidebar"
            >
              <PanelLeftClose size={16} />
            </button>
          </div>

          <div className="sidebar__stats">
            <span>
              <b>{diagram.tables.length}</b> tables
            </span>
            <span>
              <b>{diagram.relationships.length}</b> foreign keys
            </span>
            <span>
              <b>{schemas.length}</b> {schemas.length === 1 ? 'schema' : 'schemas'}
            </span>
          </div>

          <label className="search-box">
            <Search size={15} />
            <input
              ref={searchRef}
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter' && visibleTables[0]) {
                  focusTable(relationId(visibleTables[0].schema, visibleTables[0].name));
                  searchRef.current?.blur();
                }
              }}
              placeholder="Search tables, columns, types"
              autoComplete="off"
              spellCheck={false}
              aria-label="Search tables, columns, and types"
            />
            {query ? (
              <button className="icon-button" onClick={() => setQuery('')} aria-label="Clear search">
                <X size={14} />
              </button>
            ) : (
              <kbd>/</kbd>
            )}
          </label>

          {schemas.length > 1 && (
            <section className="sidebar__section">
              <h3>Schemas</h3>
              {schemas.map((schema) => {
                const hidden = hiddenSchemas.has(schema);
                const count = diagram.tables.filter((table) => table.schema === schema).length;
                return (
                  <button
                    key={schema}
                    className={`schema-toggle ${hidden ? 'is-hidden' : ''}`}
                    onClick={() => toggleSchema(schema)}
                    title={hidden ? `Show ${schema}` : `Hide ${schema}`}
                  >
                    <span className="swatch" style={{ background: colors.get(schema) }} />
                    <span className="schema-toggle__name">{schema}</span>
                    <span className="count">{count}</span>
                    {hidden ? <EyeOff size={14} /> : <Eye size={14} />}
                  </button>
                );
              })}
            </section>
          )}

          <section className="sidebar__section sidebar__tables">
            <h3>
              Tables
              {normalizedQuery && <span className="count">{visibleTables.length} matches</span>}
            </h3>
            {visibleTables.length === 0 && <p className="empty-copy">No tables match “{query}”.</p>}
            <div className="table-list">
              {visibleTables.map((table) => {
                const id = relationId(table.schema, table.name);
                const tableStat = stats.get(id);
                return (
                  <button
                    key={id}
                    className={`table-list__item ${id === selectedId ? 'is-active' : ''}`}
                    onClick={() => focusTable(id)}
                    title={`${table.schema}.${table.name}`}
                  >
                    <span className="swatch" style={{ background: colors.get(table.schema) }} />
                    <span className="table-list__name">
                      {schemas.length > 1 && <em>{table.schema}.</em>}
                      {table.name}
                    </span>
                    <span className="count">
                      {(tableStat?.incoming ?? 0) + (tableStat?.outgoing ?? 0) > 0 && <Link2 size={11} />}
                      {table.columns.length}
                    </span>
                  </button>
                );
              })}
            </div>
          </section>

          <footer className="sidebar__keys">
            <span><kbd>/</kbd> search</span>
            <span><kbd>1</kbd><kbd>2</kbd><kbd>3</kbd> detail</span>
            <span><kbd>f</kbd> fit</span>
            <span><kbd>r</kbd> related</span>
            <span><kbd>t</kbd> theme</span>
          </footer>
        </aside>
      )}

      <main className="canvas-wrap">
        <div className="toolbar">
          {!sidebarOpen && (
            <button className="tool" onClick={() => setSidebarOpen(true)} title="Show sidebar (b)">
              <PanelLeft size={15} />
              <span className="tool__db">{diagram.database}</span>
            </button>
          )}
          <div className="segmented" role="radiogroup" aria-label="Column detail">
            {(
              [
                ['full', 'All columns'],
                ['keys', 'Keys'],
                ['compact', 'Tables'],
              ] as const
            ).map(([value, label], index) => (
              <button
                key={value}
                role="radio"
                aria-checked={density === value}
                className={density === value ? 'is-active' : ''}
                onClick={() => setDensity(value)}
                title={`${label} (${index + 1})`}
              >
                {label}
              </button>
            ))}
          </div>
          <div className="toolbar__spacer" />
          <button
            className={`tool ${focusRelated ? 'is-active' : ''}`}
            onClick={() => setFocusRelated((value) => !value)}
            disabled={!selectedId}
            title="Show only the selected table and its relations (r)"
          >
            <Crosshair size={15} /> Related only
          </button>
          <button className="tool" onClick={() => void fitView({ padding: FIT_PADDING, duration: 350 })} title="Fit to screen (f)">
            <Scan size={15} /> Fit
          </button>
          <div className="menu">
            <button className="tool" onClick={() => setExportOpen((value) => !value)} aria-expanded={exportOpen}>
              <Download size={15} /> Export <ChevronDown size={13} />
            </button>
            {exportOpen && (
              <div className="menu__panel" role="menu">
                <button role="menuitem" onClick={() => void exportMermaid('copy')}>
                  <Copy size={14} /> Copy as Mermaid
                </button>
                <button role="menuitem" onClick={() => void exportMermaid('download')}>
                  <Download size={14} /> Download Mermaid (.mmd)
                </button>
                <button
                  role="menuitem"
                  onClick={() => {
                    download(`${diagram.database}-schema.json`, JSON.stringify(diagram, null, 2), 'application/json');
                    setExportOpen(false);
                    notify('Downloaded schema JSON');
                  }}
                >
                  <Download size={14} /> Download JSON
                </button>
              </div>
            )}
          </div>
          <button className="tool icon-only" onClick={reload} disabled={reloading} title="Reload schema from Mantra">
            {reloading ? <LoaderCircle className="spin" size={15} /> : <RefreshCw size={15} />}
          </button>
          <button
            className="tool icon-only"
            onClick={toggleTheme}
            title={`Switch to ${theme === 'dark' ? 'light' : 'dark'} theme (t)`}
            aria-label="Toggle theme"
          >
            {theme === 'dark' ? <Sun size={15} /> : <Moon size={15} />}
          </button>
        </div>

        {diagram.tables.length === 0 ? (
          <div className="center-state">
            <Table2 size={28} />
            <h1>No tables yet</h1>
            <p>Create a table in Mantra, then use Reload to map it here.</p>
          </div>
        ) : (
          <ReactFlow<DiagramNode, RelationshipEdgeType>
            nodes={displayNodes}
            edges={displayEdges}
            nodeTypes={nodeTypes}
            edgeTypes={edgeTypes}
            onNodesChange={onNodesChange}
            onNodeClick={(_, node) => node.type === 'databaseTable' && setSelectedId(node.id)}
            onNodeDoubleClick={(_, node) => node.type === 'databaseTable' && focusTable(node.id)}
            onEdgeMouseEnter={(_, edge) => setHoveredEdge(edge.id)}
            onEdgeMouseLeave={() => setHoveredEdge(null)}
            onEdgeClick={(_, edge) => focusTable(edge.target)}
            onPaneClick={() => {
              setSelectedId(null);
              setFocusRelated(false);
              setExportOpen(false);
            }}
            nodesConnectable={false}
            edgesReconnectable={false}
            elementsSelectable={false}
            minZoom={0.05}
            maxZoom={2.5}
            colorMode={theme}
            proOptions={{ hideAttribution: true }}
            onlyRenderVisibleElements={diagram.tables.length > 150}
          >
            <Background variant={BackgroundVariant.Dots} gap={24} size={1.2} className="canvas-dots" />
            {diagram.tables.length > 10 && (
              <MiniMap
                pannable
                zoomable
                nodeColor={(node) =>
                  node.type === 'schemaGroup'
                    ? 'transparent'
                    : ((node.data as TableNode['data']).color ?? '#888')
                }
                nodeStrokeWidth={0}
                className="minimap"
              />
            )}
            <Controls showInteractive={false} position="bottom-left" />
          </ReactFlow>
        )}

        {layoutBusy && (
          <div className="layout-busy">
            <LoaderCircle className="spin" size={15} /> Arranging tables…
          </div>
        )}
        {toast && (
          <div className="toast" role="status">
            <Check size={14} /> {toast}
          </div>
        )}

        {selectedTable && (
          <TableInspector
            table={selectedTable}
            color={colors.get(selectedTable.schema) ?? '#888'}
            relationships={diagram.relationships}
            foreignKeyColumns={stats.get(selectedId!)?.foreignKeyColumns ?? new Set()}
            onNavigate={(schema, table) => focusTable(relationId(schema, table))}
            onClose={() => {
              setSelectedId(null);
              setFocusRelated(false);
            }}
            notify={notify}
          />
        )}
      </main>
    </div>
  );
}

function TableInspector({
  table,
  color,
  relationships,
  foreignKeyColumns,
  onNavigate,
  onClose,
  notify,
}: {
  table: DiagramTable;
  color: string;
  relationships: DiagramRelationship[];
  foreignKeyColumns: Set<string>;
  onNavigate: (schema: string, table: string) => void;
  onClose: () => void;
  notify: (message: string) => void;
}) {
  const references = relationships.filter(
    (relationship) => relationship.source_schema === table.schema && relationship.source_table === table.name,
  );
  const referencedBy = relationships.filter(
    (relationship) => relationship.target_schema === table.schema && relationship.target_table === table.name,
  );
  const qualified = `${quoteIdentifier(table.schema)}.${quoteIdentifier(table.name)}`;

  return (
    <aside className="inspector" style={{ '--schema': color } as React.CSSProperties} aria-label={`${table.name} details`}>
      <header className="inspector__header">
        <div>
          <span className="eyebrow">
            <span className="swatch" style={{ background: color }} /> {table.schema} · {table.kind}
          </span>
          <h2>{table.name}</h2>
        </div>
        <button className="icon-button" onClick={onClose} aria-label="Close details">
          <X size={16} />
        </button>
      </header>
      <div className="inspector__stats">
        <span><b>{table.columns.length}</b> columns</span>
        {table.kind.includes('table') && table.estimated_rows > 0 && (
          <span><b>~{compactNumber(table.estimated_rows)}</b> rows</span>
        )}
        <span><b>{references.length}</b> refs out</span>
        <span><b>{referencedBy.length}</b> refs in</span>
      </div>
      <div className="inspector__actions">
        <button
          className="tool"
          onClick={async () =>
            notify((await copyText(`SELECT * FROM ${qualified} LIMIT 100;`)) ? 'Copied SELECT' : 'Copy failed')
          }
        >
          <Copy size={14} /> Copy SELECT
        </button>
        <button
          className="tool"
          onClick={async () => notify((await copyText(qualified)) ? 'Copied table name' : 'Copy failed')}
        >
          <Copy size={14} /> Copy name
        </button>
      </div>

      <section>
        <h3>Columns</h3>
        <div className="inspector__columns">
          {table.columns.map((column) => (
            <div className="inspector-column" key={column.name}>
              <div className="inspector-column__line">
                <span className="inspector-column__icon">
                  {column.primary_key ? (
                    <KeyRound size={12} className="icon-pk" />
                  ) : foreignKeyColumns.has(column.name) ? (
                    <Link2 size={12} className="icon-fk" />
                  ) : null}
                </span>
                <strong>{column.name}</strong>
                <code title={column.data_type}>{shortType(column.data_type)}</code>
              </div>
              <div className="inspector-column__meta">
                {column.primary_key && <span className="flag flag--pk">PK</span>}
                {foreignKeyColumns.has(column.name) && <span className="flag flag--fk">FK</span>}
                {column.unique && !column.primary_key && <span className="flag">UNIQUE</span>}
                <span className={`flag ${column.nullable ? '' : 'flag--strong'}`}>
                  {column.nullable ? 'NULL' : 'NOT NULL'}
                </span>
                {column.default && <code className="default" title={column.default}>= {column.default}</code>}
              </div>
              {column.comment && <p>{column.comment}</p>}
            </div>
          ))}
        </div>
      </section>

      <RelationshipList
        title="References"
        empty="This table has no foreign keys."
        relationships={references}
        direction="out"
        onNavigate={onNavigate}
      />
      <RelationshipList
        title="Referenced by"
        empty="No tables reference this one."
        relationships={referencedBy}
        direction="in"
        onNavigate={onNavigate}
      />
    </aside>
  );
}

function RelationshipList({
  title,
  empty,
  relationships,
  direction,
  onNavigate,
}: {
  title: string;
  empty: string;
  relationships: DiagramRelationship[];
  direction: 'in' | 'out';
  onNavigate: (schema: string, table: string) => void;
}) {
  return (
    <section>
      <h3>
        {title} <span className="count">{relationships.length}</span>
      </h3>
      {relationships.length === 0 && <p className="empty-copy">{empty}</p>}
      {relationships.map((relationship) => {
        const otherSchema = direction === 'out' ? relationship.target_schema : relationship.source_schema;
        const otherTable = direction === 'out' ? relationship.target_table : relationship.source_table;
        const localColumns = direction === 'out' ? relationship.source_columns : relationship.target_columns;
        const otherColumns = direction === 'out' ? relationship.target_columns : relationship.source_columns;
        return (
          <button
            key={relationship.name}
            className="relation-item"
            onClick={() => onNavigate(otherSchema, otherTable)}
            title={relationship.name}
          >
            <span className="relation-item__columns">{localColumns.join(', ')}</span>
            {direction === 'out' ? <ArrowRight size={13} /> : <ArrowLeft size={13} />}
            <span className="relation-item__target">
              {otherSchema}.{otherTable}
              <em>({otherColumns.join(', ')})</em>
            </span>
            <small>
              {relationship.source_unique ? 'one-to-one' : 'many-to-one'}
              {relationship.on_delete !== 'NO ACTION' && ` · on delete ${relationship.on_delete.toLowerCase()}`}
            </small>
          </button>
        );
      })}
    </section>
  );
}

function initialTheme(): Theme {
  return window.matchMedia?.('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
}

function Viewer() {
  const [diagram, setDiagram] = useState<SchemaDiagram | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [reloading, setReloading] = useState(false);
  const [theme, setTheme] = useState<Theme>(initialTheme);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);

  const load = useCallback(async () => {
    const base = window.location.pathname.replace(/\/$/, '');
    const response = await fetch(`${base}/schema`, { cache: 'no-store' });
    if (!response.ok) {
      throw new Error(
        response.status === 404
          ? 'This viewer link has expired. Press Space d v in Mantra to open a new one.'
          : `Schema request failed (${response.status})`,
      );
    }
    return (await response.json()) as SchemaDiagram;
  }, []);

  useEffect(() => {
    load()
      .then(setDiagram)
      .catch((reason: unknown) =>
        setError(
          reason instanceof TypeError
            ? 'Mantra is no longer running. Start it again and press Space d v.'
            : reason instanceof Error
              ? reason.message
              : 'Could not load schema metadata',
        ),
      );
  }, [load]);

  const reload = useCallback(() => {
    setReloading(true);
    load()
      .then((next) => {
        setDiagram(next);
        setError(null);
      })
      .catch(() => setError('Mantra is no longer running. Start it again and press Space d v.'))
      .finally(() => setReloading(false));
  }, [load]);

  const toggleTheme = useCallback(() => setTheme((current) => (current === 'dark' ? 'light' : 'dark')), []);

  if (error) {
    return (
      <div className="center-state center-state--error">
        <Database size={28} />
        <h1>Schema unavailable</h1>
        <p>{error}</p>
      </div>
    );
  }
  if (!diagram) {
    return (
      <div className="center-state">
        <LoaderCircle className="spin" size={28} />
        <h1>Mapping your database</h1>
        <p>Reading tables, columns, keys, and relationships…</p>
      </div>
    );
  }
  return (
    <SchemaCanvas diagram={diagram} reload={reload} reloading={reloading} theme={theme} toggleTheme={toggleTheme} />
  );
}

export function SchemaApp() {
  return (
    <ReactFlowProvider>
      <Viewer />
    </ReactFlowProvider>
  );
}
