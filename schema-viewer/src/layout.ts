import ELK from 'elkjs/lib/elk.bundled.js';
import type { ElkExtendedEdge, ElkNode } from 'elkjs/lib/elk-api';
import type { Edge, Node } from '@xyflow/react';
import type { DiagramColumn, DiagramRelationship, DiagramTable, SchemaDiagram } from './types';

/** How much of each table is drawn: every column, only key columns, or the header only. */
export type Density = 'full' | 'keys' | 'compact';

export const NODE_WIDTH = 272;
export const HEADER_HEIGHT = 46;
export const ROW_HEIGHT = 26;
export const MORE_HEIGHT = 26;
export const BODY_PADDING = 6;

const PALETTE = ['#5b8def', '#e0954a', '#45b08c', '#c061cb', '#d65a6f', '#33aebf', '#b39a2c', '#8a7cf0'];

export const relationId = (schema: string, table: string) => `${schema}.${table}`;
export const groupId = (schema: string) => `schema:${schema}`;
export const handleId = (side: 'in' | 'out', column?: string) =>
  column ? `${side}:${column}` : `${side}:table`;

export const schemaColors = (schemas: string[]) =>
  new Map(schemas.map((schema, index) => [schema, PALETTE[index % PALETTE.length]]));

export type TableNodeData = Record<string, unknown> & {
  table: DiagramTable;
  color: string;
  columns: DiagramColumn[];
  hiddenCount: number;
  foreignKeyColumns: string[];
  referencedColumns: string[];
  incoming: number;
  outgoing: number;
  dimmed?: boolean;
  matched?: boolean;
};

export type GroupNodeData = Record<string, unknown> & {
  schema: string;
  color: string;
  tables: number;
};

export type Point = { x: number; y: number };

export type RelationshipEdgeData = Record<string, unknown> & {
  relationship: DiagramRelationship;
  color: string;
  /** Orthogonal route from the layout engine, in flow coordinates; dropped once a node moves. */
  route?: Point[];
  crossSchema?: boolean;
  highlighted?: boolean;
  hovered?: boolean;
  dimmed?: boolean;
};

export type TableNode = Node<TableNodeData, 'databaseTable'>;
export type GroupNode = Node<GroupNodeData, 'schemaGroup'>;
export type DiagramNode = TableNode | GroupNode;
export type RelationshipEdge = Edge<RelationshipEdgeData, 'relationship'>;

export type TableStats = {
  foreignKeyColumns: Set<string>;
  referencedColumns: Set<string>;
  incoming: number;
  outgoing: number;
};

export function tableStats(diagram: SchemaDiagram) {
  const stats = new Map<string, TableStats>();
  for (const table of diagram.tables) {
    stats.set(relationId(table.schema, table.name), {
      foreignKeyColumns: new Set(),
      referencedColumns: new Set(),
      incoming: 0,
      outgoing: 0,
    });
  }
  for (const relationship of diagram.relationships) {
    const child = stats.get(relationId(relationship.source_schema, relationship.source_table));
    const parent = stats.get(relationId(relationship.target_schema, relationship.target_table));
    if (child) {
      child.outgoing += 1;
      relationship.source_columns.forEach((column) => child.foreignKeyColumns.add(column));
    }
    if (parent) {
      parent.incoming += 1;
      relationship.target_columns.forEach((column) => parent.referencedColumns.add(column));
    }
  }
  return stats;
}

function visibleColumns(table: DiagramTable, density: Density, stats: TableStats) {
  if (density === 'full') return table.columns;
  if (density === 'compact') return [];
  return table.columns.filter(
    (column) =>
      column.primary_key ||
      column.unique ||
      stats.foreignKeyColumns.has(column.name) ||
      stats.referencedColumns.has(column.name),
  );
}

export function nodeHeight(visible: number, hidden: number) {
  const body = visible > 0 ? visible * ROW_HEIGHT + BODY_PADDING * 2 : 0;
  return HEADER_HEIGHT + body + (hidden > 0 ? MORE_HEIGHT : 0);
}

const elk = new ELK();

/** Orders schemas so that heavily connected schemas are packed next to each other. */
function orderSchemas(schemas: string[], relationships: DiagramRelationship[]) {
  const weight = new Map<string, number>();
  const key = (a: string, b: string) => [a, b].sort().join('\u0000');
  for (const relationship of relationships) {
    if (relationship.source_schema === relationship.target_schema) continue;
    const pair = key(relationship.source_schema, relationship.target_schema);
    weight.set(pair, (weight.get(pair) ?? 0) + 1);
  }
  const degree = (schema: string) =>
    [...weight].reduce((sum, [pair, count]) => sum + (pair.split('\u0000').includes(schema) ? count : 0), 0);
  const remaining = [...schemas].sort((a, b) => degree(b) - degree(a) || a.localeCompare(b));
  const ordered = remaining.length ? [remaining.shift()!] : [];
  while (remaining.length) {
    const last = ordered[ordered.length - 1];
    remaining.sort((a, b) => (weight.get(key(last, b)) ?? 0) - (weight.get(key(last, a)) ?? 0));
    ordered.push(remaining.shift()!);
  }
  return ordered;
}

/**
 * Lays tables out left-to-right from referenced (parent) tables to referencing (child) tables,
 * grouping tables of the same schema into labelled containers when several schemas are shown.
 */
export async function layoutDiagram(
  diagram: SchemaDiagram,
  density: Density,
  hiddenSchemas: Set<string>,
  colors: Map<string, string>,
  aspectRatio = 1.6,
  onlyTables?: Set<string>,
): Promise<{ nodes: DiagramNode[]; edges: RelationshipEdge[] }> {
  const stats = tableStats(diagram);
  const tables = diagram.tables.filter(
    (table) =>
      !hiddenSchemas.has(table.schema) &&
      (!onlyTables || onlyTables.has(relationId(table.schema, table.name))),
  );
  const visibleIds = new Set(tables.map((table) => relationId(table.schema, table.name)));
  const relationships = diagram.relationships.filter(
    (relationship) =>
      visibleIds.has(relationId(relationship.source_schema, relationship.source_table)) &&
      visibleIds.has(relationId(relationship.target_schema, relationship.target_table)),
  );
  const schemas = [...new Set(tables.map((table) => table.schema))].sort();
  const grouped = schemas.length > 1;

  const shapes = new Map(
    tables.map((table) => {
      const id = relationId(table.schema, table.name);
      const tableStat = stats.get(id)!;
      const columns = visibleColumns(table, density, tableStat);
      const hiddenCount = table.columns.length - columns.length;
      return [id, { table, columns, hiddenCount, height: nodeHeight(columns.length, hiddenCount) }];
    }),
  );

  // Ports pin each relationship to the row of its column, so routes end exactly on that row.
  const portY = (id: string, column?: string) => {
    const index = column ? shapes.get(id)!.columns.findIndex((entry) => entry.name === column) : -1;
    return index < 0 ? HEADER_HEIGHT / 2 : HEADER_HEIGHT + BODY_PADDING + index * ROW_HEIGHT + ROW_HEIGHT / 2;
  };
  const portId = (id: string, side: 'in' | 'out', column?: string) =>
    `${id}::${side}:${portY(id, column) === HEADER_HEIGHT / 2 ? 'table' : column}`;
  const ports = new Map<string, Map<string, ElkNode>>();
  const addPort = (id: string, side: 'in' | 'out', column?: string) => {
    const key = portId(id, side, column);
    const tablePorts = ports.get(id) ?? new Map<string, ElkNode>();
    tablePorts.set(key, {
      id: key,
      width: 0,
      height: 0,
      x: side === 'in' ? 0 : NODE_WIDTH,
      y: portY(id, column),
      layoutOptions: { 'elk.port.side': side === 'in' ? 'WEST' : 'EAST' },
    });
    ports.set(id, tablePorts);
    return key;
  };
  const edgePorts = relationships.map((relationship) => {
    const parent = relationId(relationship.target_schema, relationship.target_table);
    const child = relationId(relationship.source_schema, relationship.source_table);
    return {
      source: addPort(parent, 'out', relationship.target_columns[0]),
      target: addPort(child, 'in', relationship.source_columns[0]),
    };
  });

  const elkTable = (id: string): ElkNode => ({
    id,
    width: NODE_WIDTH,
    height: shapes.get(id)!.height,
    ports: [...(ports.get(id)?.values() ?? [])],
    layoutOptions: { 'elk.portConstraints': 'FIXED_POS' },
  });
  const crossSchema = (index: number) =>
    relationships[index].source_schema !== relationships[index].target_schema;

  /** Layered layout of one set of tables; route points are relative to the returned box. */
  const layoutTables = async (ids: string[], edgeIndexes: number[], padding: string) => {
    const graph: ElkNode = await elk.layout({
      id: 'root',
      layoutOptions: {
        'elk.algorithm': 'layered',
        'elk.direction': 'RIGHT',
        'elk.edgeRouting': 'ORTHOGONAL',
        'elk.padding': padding,
        'elk.layered.spacing.nodeNodeBetweenLayers': '96',
        'elk.layered.spacing.edgeNodeBetweenLayers': '28',
        'elk.spacing.nodeNode': '36',
        'elk.spacing.componentComponent': '56',
        'elk.layered.considerModelOrder.strategy': 'NODES_AND_EDGES',
        'elk.separateConnectedComponents': 'true',
        'elk.aspectRatio': aspectRatio.toFixed(2),
        'elk.json.edgeCoords': 'ROOT',
      },
      children: ids.map(elkTable),
      edges: edgeIndexes.map((index) => ({
        id: `e${index}`,
        sources: [edgePorts[index].source],
        targets: [edgePorts[index].target],
      })),
    });
    const routes = new Map<number, Point[]>();
    for (const edge of (graph.edges ?? []) as ElkExtendedEdge[]) {
      const section = edge.sections?.[0];
      if (section) {
        routes.set(Number(edge.id.slice(1)), [
          section.startPoint,
          ...(section.bendPoints ?? []),
          section.endPoint,
        ]);
      }
    }
    return { graph, routes };
  };

  const nodes: DiagramNode[] = [];
  const routes = new Map<number, Point[]>();
  const placeTable = (elkNode: ElkNode, parentId?: string) => {
    const shape = shapes.get(elkNode.id)!;
    const tableStat = stats.get(elkNode.id)!;
    nodes.push({
      id: elkNode.id,
      type: 'databaseTable',
      position: { x: elkNode.x ?? 0, y: elkNode.y ?? 0 },
      ...(parentId ? { parentId, extent: 'parent' as const } : {}),
      width: NODE_WIDTH,
      height: shape.height,
      data: {
        table: shape.table,
        color: colors.get(shape.table.schema) ?? PALETTE[0],
        columns: shape.columns,
        hiddenCount: shape.hiddenCount,
        foreignKeyColumns: [...tableStat.foreignKeyColumns],
        referencedColumns: [...tableStat.referencedColumns],
        incoming: tableStat.incoming,
        outgoing: tableStat.outgoing,
      },
    });
  };
  const allIndexes = relationships.map((_, index) => index);
  const tableIds = (schema?: string) =>
    tables
      .filter((table) => !schema || table.schema === schema)
      .map((table) => relationId(table.schema, table.name));

  if (!grouped) {
    const { graph, routes: tableRoutes } = await layoutTables(tableIds(), allIndexes, '[top=0,left=0,bottom=0,right=0]');
    tableRoutes.forEach((route, index) => routes.set(index, route));
    graph.children?.forEach((child) => placeTable(child));
  } else {
    // Phase 1: each schema on its own, so routes inside a schema never cross another schema.
    const groups = await Promise.all(
      orderSchemas(schemas, relationships).map(async (schema) => ({
        schema,
        ...(await layoutTables(
          tableIds(schema),
          allIndexes.filter(
            (index) => !crossSchema(index) && relationships[index].source_schema === schema,
          ),
          '[top=58,left=28,bottom=28,right=28]',
        )),
      })),
    );
    // Phase 2: pack the schema boxes to roughly the screen's aspect ratio.
    const packed = await elk.layout({
      id: 'root',
      layoutOptions: {
        'elk.algorithm': 'rectpacking',
        'elk.aspectRatio': aspectRatio.toFixed(2),
        'elk.spacing.nodeNode': '64',
        'elk.rectpacking.trybox': 'false',
      },
      children: groups.map(({ schema, graph }) => ({
        id: groupId(schema),
        width: graph.width ?? 0,
        height: graph.height ?? 0,
      })),
    });
    const positions = new Map(packed.children?.map((child) => [child.id, child]));
    for (const { schema, graph, routes: groupRoutes } of groups) {
      const box = positions.get(groupId(schema));
      const origin = { x: box?.x ?? 0, y: box?.y ?? 0 };
      nodes.push({
        id: groupId(schema),
        type: 'schemaGroup',
        position: origin,
        width: graph.width,
        height: graph.height,
        selectable: false,
        zIndex: -1,
        data: { schema, color: colors.get(schema) ?? PALETTE[0], tables: graph.children?.length ?? 0 },
      });
      graph.children?.forEach((child) => placeTable(child, groupId(schema)));
      groupRoutes.forEach((route, index) =>
        routes.set(
          index,
          route.map((point) => ({ x: point.x + origin.x, y: point.y + origin.y })),
        ),
      );
    }
  }

  const edges: RelationshipEdge[] = relationships.map((relationship, index) => {
    const parent = relationId(relationship.target_schema, relationship.target_table);
    const child = relationId(relationship.source_schema, relationship.source_table);
    const parentColumn = relationship.target_columns[0];
    const childColumn = relationship.source_columns[0];
    const parentShows = shapes.get(parent)?.columns.some((column) => column.name === parentColumn);
    const childShows = shapes.get(child)?.columns.some((column) => column.name === childColumn);
    return {
      id: `${relationship.name}-${index}`,
      source: parent,
      target: child,
      sourceHandle: handleId('out', parentShows ? parentColumn : undefined),
      targetHandle: handleId('in', childShows ? childColumn : undefined),
      type: 'relationship',
      zIndex: 1,
      data: {
        relationship,
        color: colors.get(relationship.source_schema) ?? PALETTE[0],
        route: routes.get(index),
        crossSchema: crossSchema(index),
      },
    };
  });
  return { nodes, edges };
}
