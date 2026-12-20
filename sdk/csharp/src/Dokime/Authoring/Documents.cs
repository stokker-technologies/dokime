/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using System.Text.RegularExpressions;

namespace Dokime.Documents;

// Each Value Is Composed With Object Initializers And Converts Into Its Canonical Message, Copying Its Operands.

/// <summary>A Card a Section Holds.</summary>
public interface ICard
{
  Card ToCard();
}

/// <summary>One Plotted Value: Its Own Y, Optional Z and Colour, Drawn Against the Plot's Axes.</summary>
public sealed record Trace(DataExpression? Y = null)
{
  public DataExpression? Z
  {
    get; init;
  }
  public DataExpression? Color
  {
    get; init;
  }
  public ColorScale ColorScale { get; init; } = ColorScale.Thermal;
  public TraceAxis Axis { get; init; } = TraceAxis.Left;

  public static implicit operator Trace(DataExpression y) => new(y);

  public global::Dokime.Trace ToMessage() => new()
  {
    Y = Y?.Clone(),
    Z = Z?.Clone(),
    Color = Color?.Clone(),
    ColorScale = Color is null ? ColorScale.Unspecified : ColorScale,
    Axis = Axis,
  };
}

/// <summary>Keeps the Rows Whose Expression Satisfies the Operator Against the Value.</summary>
public sealed record Filter(DataExpression Expression, FilterOperator Operator, Value? Value = null)
{
  public DocumentFilter ToMessage() => new() { Expression = Expression.Clone(), Operator = Operator, Value = Value?.Clone() };
}

/// <summary>A Grid Chart's Row, Column and Frame Bindings With Their Entries and Highlights.</summary>
public sealed record Grid(DataExpression Row, DataExpression Column, DataExpression Frame)
{
  public IReadOnlyList<GridAxisEntry> Rows { get; init; } = [];
  public IReadOnlyList<GridAxisEntry> Columns { get; init; } = [];
  public IReadOnlyList<GridHighlight> Highlights { get; init; } = [];
  public string SummaryLabel { get; init; } = "";

  public global::Dokime.GridChart ToMessage()
  {
    var grid = new global::Dokime.GridChart { Row = Row.Clone(), Column = Column.Clone(), Frame = Frame.Clone(), SummaryLabel = SummaryLabel };
    grid.Rows.Add(Rows.Select(entry => entry.Clone()));
    grid.Columns.Add(Columns.Select(entry => entry.Clone()));
    grid.Highlights.Add(Highlights.Select(highlight => highlight.Clone()));
    return grid;
  }
}

/// <summary>A Plot of One Kind: It Owns X, Axes, Scales and Window; Each Trace Owns One Plotted Value.</summary>
public abstract record Plot : ICard
{
  protected abstract PlotKind Kind
  {
    get;
  }
  /// <summary>The Plot's Title; Left Unset, the First Trace Names It.</summary>
  public string? Label
  {
    get; init;
  }
  public string? Id
  {
    get; init;
  }
  /// <summary>One Sentence on What the Plot Shows, Under Its Title.</summary>
  public string Description { get; init; } = "";
  /// <summary>The Plotted Values, One Trace Each; an Expression Converts Into a Left-Axis Trace.</summary>
  public IReadOnlyList<Trace> Y { get; init; } = [];
  public string Unit { get; init; } = "";
  /// <summary>The Columns the Card Spans: Of Twelve in a Section, or of Its Layout's Widths.</summary>
  public uint? Columns
  {
    get; init;
  }
  /// <summary>The Rows the Card Spans in Its Section or Layout.</summary>
  public uint? Rows
  {
    get; init;
  }
  public IReadOnlyList<Filter> Filters { get; init; } = [];

  /// <summary>Writes This Kind's Own Options.</summary>
  protected abstract void Options(global::Dokime.Plot plot);

  public global::Dokime.Plot ToMessage()
  {
    var plot = new global::Dokime.Plot { Kind = Kind, Unit = Unit };
    plot.Traces.Add(Y.Select(trace => trace.ToMessage()));
    plot.Filters.Add(Filters.Select(filter => filter.ToMessage()));
    Options(plot);
    var named = plot.Traces.FirstOrDefault() is { } first ? first.Z ?? first.Y : plot.X;
    plot.Metadata = Labels.Metadata(Label ?? (named is null ? "Plot" : Labels.Of(named)), Id);
    plot.Metadata.Description = Description;
    return plot;
  }

  public Card ToCard()
  {
    var plot = ToMessage();
    return new Card { Metadata = plot.Metadata.Clone(), Plot = plot, Layout = Labels.Placement(Columns, Rows) };
  }

  public static implicit operator global::Dokime.Plot(Plot plot) => plot.ToMessage();
}

public sealed record TimeSeries : Plot
{
  protected override PlotKind Kind => PlotKind.TimeSeries;
  public DataExpression? SeriesBy
  {
    get; init;
  }
  public PlotStyle Style
  {
    get; init;
  }
  public AxisScale YScale
  {
    get; init;
  }
  public uint? DisplayPoints
  {
    get; init;
  }
  public IReadOnlyList<ReferenceLine> ReferenceLines { get; init; } = [];
  public IReadOnlyList<ReferenceBand> ReferenceBands { get; init; } = [];
  public IReadOnlyList<string> Markers { get; init; } = [];

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.SeriesBy = SeriesBy?.Clone();
    plot.Style = Style;
    plot.YScale = YScale;
    if (DisplayPoints is { } points)
      plot.DisplayPoints = points;
    plot.ReferenceLines.Add(ReferenceLines.Select(line => line.Clone()));
    plot.ReferenceBands.Add(ReferenceBands.Select(band => band.Clone()));
    plot.MarkerRecords.Add(Markers);
  }
}
public sealed record FrequencySeries : Plot
{
  protected override PlotKind Kind => PlotKind.FrequencySeries;
  public PlotStyle Style
  {
    get; init;
  }
  public AxisScale XScale
  {
    get; init;
  }
  public AxisScale YScale
  {
    get; init;
  }
  public double? SampleRateHz
  {
    get; init;
  }
  public uint? InputSamples
  {
    get; init;
  }
  public IReadOnlyList<ReferenceLine> ReferenceLines { get; init; } = [];
  public IReadOnlyList<ReferenceBand> ReferenceBands { get; init; } = [];

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.Style = Style;
    plot.XScale = XScale;
    plot.YScale = YScale;
    if (SampleRateHz is { } rate)
      plot.SampleRateHz = rate;
    if (InputSamples is { } samples)
      plot.InputSamples = samples;
    plot.ReferenceLines.Add(ReferenceLines.Select(line => line.Clone()));
    plot.ReferenceBands.Add(ReferenceBands.Select(band => band.Clone()));
  }
}
public sealed record Xy : Plot
{
  protected override PlotKind Kind => PlotKind.Xy;
  public DataExpression? X
  {
    get; init;
  }
  public DataExpression? SeriesBy
  {
    get; init;
  }
  public PlotStyle Style
  {
    get; init;
  }
  public AxisScale XScale
  {
    get; init;
  }
  public AxisScale YScale
  {
    get; init;
  }
  public XyInterval? Interval
  {
    get; init;
  }
  public uint? DisplayPoints
  {
    get; init;
  }
  public IReadOnlyList<ReferenceLine> ReferenceLines { get; init; } = [];
  public IReadOnlyList<ReferenceBand> ReferenceBands { get; init; } = [];

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.X = X?.Clone();
    plot.SeriesBy = SeriesBy?.Clone();
    plot.Style = Style;
    plot.XScale = XScale;
    plot.YScale = YScale;
    if (Interval is { } interval)
      plot.Interval = interval;
    if (DisplayPoints is { } points)
      plot.DisplayPoints = points;
    plot.ReferenceLines.Add(ReferenceLines.Select(line => line.Clone()));
    plot.ReferenceBands.Add(ReferenceBands.Select(band => band.Clone()));
  }
}
public sealed record Trajectory : Plot
{
  protected override PlotKind Kind => PlotKind.Trajectory;
  public DataExpression? X
  {
    get; init;
  }
  public DataExpression? SeriesBy
  {
    get; init;
  }
  public PlotStyle Style
  {
    get; init;
  }
  public AxisScale XScale
  {
    get; init;
  }
  public AxisScale YScale
  {
    get; init;
  }
  public uint? DisplayPoints
  {
    get; init;
  }
  public IReadOnlyList<ReferenceLine> ReferenceLines { get; init; } = [];
  public IReadOnlyList<ReferenceBand> ReferenceBands { get; init; } = [];

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.X = X?.Clone();
    plot.SeriesBy = SeriesBy?.Clone();
    plot.Style = Style;
    plot.XScale = XScale;
    plot.YScale = YScale;
    if (DisplayPoints is { } points)
      plot.DisplayPoints = points;
    plot.ReferenceLines.Add(ReferenceLines.Select(line => line.Clone()));
    plot.ReferenceBands.Add(ReferenceBands.Select(band => band.Clone()));
  }
}
/// <summary>A Contour Reads Each Trace's Z Over the Plot's X and the Trace's Y.</summary>
public sealed record Contour : Plot
{
  protected override PlotKind Kind => PlotKind.Contour;
  public DataExpression? X
  {
    get; init;
  }
  public Reduction? Reduction
  {
    get; init;
  }
  public ContourRender Render
  {
    get; init;
  }
  public IReadOnlyList<ReferenceLine> ReferenceLines { get; init; } = [];
  public IReadOnlyList<ReferenceBand> ReferenceBands { get; init; } = [];

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.X = X?.Clone();
    if (Reduction is { } reduction)
      plot.Reduction = reduction;
    plot.Render = Render;
    plot.ReferenceLines.Add(ReferenceLines.Select(line => line.Clone()));
    plot.ReferenceBands.Add(ReferenceBands.Select(band => band.Clone()));
  }
}
/// <summary>A Heat Strip Shows Each Cell's Last Value Unless Another Reduction Is Chosen.</summary>
public sealed record HeatStrip : Plot
{
  protected override PlotKind Kind => PlotKind.HeatStrip;
  public DataExpression? Cells
  {
    get; init;
  }
  public DataExpression? Facet
  {
    get; init;
  }
  public Reduction? Reduction { get; init; } = global::Dokime.Reduction.Last;

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.Cell = Cells?.Clone();
    plot.Facet = Facet?.Clone();
    if (Reduction is { } reduction)
      plot.Reduction = reduction;
  }
}
public sealed record GridChart : Plot
{
  protected override PlotKind Kind => PlotKind.GridChart;
  public Grid? Grid
  {
    get; init;
  }
  public Reduction? Reduction
  {
    get; init;
  }

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.Grid = Grid?.ToMessage();
    if (Reduction is { } reduction)
      plot.Reduction = reduction;
  }
}
/// <summary>A Bar per Category of X; Y Aggregates Choose Each Bar's Height.</summary>
public sealed record Bar : Plot
{
  protected override PlotKind Kind => PlotKind.Bar;
  public DataExpression? X
  {
    get; init;
  }
  public DataExpression? SeriesBy
  {
    get; init;
  }
  public BarArrangement? Arrangement
  {
    get; init;
  }
  public bool Pareto
  {
    get; init;
  }

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.X = X?.Clone();
    plot.SeriesBy = SeriesBy?.Clone();
    if (Arrangement is { } arrangement)
      plot.Arrangement = arrangement;
    plot.Pareto = Pareto;
  }
}
/// <summary>A Slice per Category of X.</summary>
public sealed record Pie : Plot
{
  protected override PlotKind Kind => PlotKind.Pie;
  public DataExpression? X
  {
    get; init;
  }
  public double? Hole
  {
    get; init;
  }

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.X = X?.Clone();
    if (Hole is { } hole)
      plot.Hole = hole;
  }
}
/// <summary>A Histogram Bins Each Trace's Y.</summary>
public sealed record Histogram : Plot
{
  protected override PlotKind Kind => PlotKind.Histogram;
  public DataExpression? SeriesBy
  {
    get; init;
  }
  public uint? Bins
  {
    get; init;
  }

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.SeriesBy = SeriesBy?.Clone();
    if (Bins is { } bins)
      plot.HistogramBins = bins;
  }
}
public sealed record BoxPlot : Plot
{
  protected override PlotKind Kind => PlotKind.BoxPlot;
  public DataExpression? SeriesBy
  {
    get; init;
  }

  protected override void Options(global::Dokime.Plot plot)
  {
    plot.SeriesBy = SeriesBy?.Clone();
  }
}

public sealed record Tile(string Label, DataExpression Value)
{
  public string Unit { get; init; } = "";
}

/// <summary>A Card of Headline Values.</summary>
public sealed record Summary(string Label = "Summary") : ICard
{
  public IReadOnlyList<Tile> Tiles { get; init; } = [];
  /// <summary>The Columns the Card Spans: Of Twelve in a Section, or of Its Layout's Widths.</summary>
  public uint? Columns
  {
    get; init;
  }
  /// <summary>The Rows the Card Spans in Its Section or Layout.</summary>
  public uint? Rows
  {
    get; init;
  }

  public Card ToCard()
  {
    var summary = new global::Dokime.Summary();
    summary.Tiles.Add(Tiles.Select(tile => new SummaryTile { Metadata = Labels.Metadata(tile.Label), Value = tile.Value.Clone(), Unit = tile.Unit }));
    return new Card { Metadata = Labels.Metadata(Label), Summary = summary, Layout = Labels.Placement(Columns, Rows) };
  }
}

/// <summary>A Markdown Card.</summary>
public sealed record Text(string Label, string Markdown) : ICard
{
  /// <summary>The Columns the Card Spans: Of Twelve in a Section, or of Its Layout's Widths.</summary>
  public uint? Columns
  {
    get; init;
  }
  /// <summary>The Rows the Card Spans in Its Section or Layout.</summary>
  public uint? Rows
  {
    get; init;
  }

  public Card ToCard() => new() { Metadata = Labels.Metadata(Label), Markdown = Markdown, Layout = Labels.Placement(Columns, Rows) };
}

/// <summary>The Execution's Records.</summary>
public sealed record Records(string Label = "Records") : ICard
{
  public string? Id
  {
    get; init;
  }
  /// <summary>The Columns the Card Spans: Of Twelve in a Section, or of Its Layout's Widths.</summary>
  public uint? Columns
  {
    get; init;
  }
  /// <summary>The Rows the Card Spans in Its Section or Layout.</summary>
  public uint? Rows
  {
    get; init;
  }

  public Card ToCard() => new() { Metadata = Labels.Metadata(Label, Id), Evidence = EvidenceCard.Records, Layout = Labels.Placement(Columns, Rows) };
}

/// <summary>The Execution's Traceability Evidence.</summary>
public sealed record Traceability(string Label = "Traceability") : ICard
{
  /// <summary>The Columns the Card Spans: Of Twelve in a Section, or of Its Layout's Widths.</summary>
  public uint? Columns
  {
    get; init;
  }
  /// <summary>The Rows the Card Spans in Its Section or Layout.</summary>
  public uint? Rows
  {
    get; init;
  }

  public Card ToCard() => new() { Metadata = Labels.Metadata(Label), Evidence = EvidenceCard.Traceability, Layout = Labels.Placement(Columns, Rows) };
}

/// <summary>
/// A Borderless Grid: Its Cards Fill Columns of Relative Widths Left to Right, Then Wrap Onto the Next Row.
/// No Widths Stacks the Cards in One Column; Widths = [1, 1] Sets Two Cards Side by Side.
/// </summary>
public sealed record Layout : ICard
{
  /// <summary>Relative Column Widths; [2, 1] Gives the First Column Two Thirds of the Width.</summary>
  public IReadOnlyList<uint> Widths { get; init; } = [];
  public IReadOnlyList<ICard> Cards { get; init; } = [];
  /// <summary>The Columns the Card Spans: Of Twelve in a Section, or of Its Layout's Widths.</summary>
  public uint? Columns
  {
    get; init;
  }
  /// <summary>The Rows the Card Spans in Its Section or Layout.</summary>
  public uint? Rows
  {
    get; init;
  }

  public Card ToCard()
  {
    var layout = new global::Dokime.Layout();
    layout.Widths.Add(Widths);
    layout.Cards.Add(Cards.Select(card => card.ToCard()));
    return new Card { Arrangement = layout, Layout = Labels.Placement(Columns, Rows) };
  }
}

/// <summary>Repeats a Section Once per Distinct Value, Labelled From the Template.</summary>
public sealed record Repeat(DataExpression Value)
{
  public string LabelTemplate { get; init; } = "";
  public DataExpression? OrderBy
  {
    get; init;
  }
}

/// <summary>A Titled Group of Cards and Nested Sections.</summary>
public sealed record Section(string Label)
{
  public string? Id
  {
    get; init;
  }
  public IReadOnlyList<ICard> Cards { get; init; } = [];
  public IReadOnlyList<Section> Sections { get; init; } = [];
  public Repeat? Repeat
  {
    get; init;
  }
  /// <summary>Starts the Section Closed; Readers Can Still Open and Close Every Section.</summary>
  public bool Collapsed
  {
    get; init;
  }

  public global::Dokime.Section ToMessage()
  {
    var section = new global::Dokime.Section { Metadata = Labels.Metadata(Label, Id), Collapsed = Collapsed };
    section.Cards.Add(Cards.Select(card => card.ToCard()));
    section.Sections.Add(Sections.Select(child => child.ToMessage()));
    if (Repeat is { } repeat)
      section.Repeat = new SectionRepeat { Value = repeat.Value.Clone(), LabelTemplate = repeat.LabelTemplate, OrderBy = repeat.OrderBy?.Clone() };
    return section;
  }

  public static implicit operator global::Dokime.Section(Section section) => section.ToMessage();
}

public sealed record Document(string Label)
{
  public string? Id
  {
    get; init;
  }
  public IReadOnlyList<Section> Sections { get; init; } = [];

  public global::Dokime.Document ToMessage()
  {
    var document = new global::Dokime.Document { Metadata = Labels.Metadata(Label, Id) };
    document.Sections.Add(Sections.Select(section => section.ToMessage()));
    WarnDuplicateCards(document.Sections);
    return document;
  }

  private static void WarnDuplicateCards(IEnumerable<global::Dokime.Section> sections)
  {
    var claimed = new Dictionary<string, string>();
    var pending = new Stack<global::Dokime.Section>(sections.Reverse());
    while (pending.TryPop(out var section))
    {
      foreach (var card in Leaves(section.Cards).Where(card => card.Metadata is { Identifier.Length: > 0 }))
      {
        var identity = card.Metadata.Identifier;
        if (!claimed.TryAdd(identity, section.Metadata?.Label ?? ""))
        {
          var title = card.Metadata.Label.Length > 0 ? card.Metadata.Label : identity;
          Console.Error.WriteLine(
            $"Give Card \"{title}\" in Section \"{section.Metadata?.Label}\" a Distinct Title or ID: a Card in Section \"{claimed[identity]}\" Already Uses \"{identity}\"");
        }
      }
      foreach (var child in section.Sections.Reverse())
        pending.Push(child);
    }
  }

  /// <summary>The Cards Looking Through Layouts, Depth First.</summary>
  private static IEnumerable<Card> Leaves(IEnumerable<Card> cards) =>
    cards.SelectMany(card => card.BodyCase == Card.BodyOneofCase.Arrangement ? Leaves(card.Arrangement.Cards) : new[] { card });

  public static implicit operator global::Dokime.Document(Document document) => document.ToMessage();
}

internal static partial class Labels
{
  /// <summary>A Card's Spans, Absent When It Declares Neither So the Card Fills Its Row.</summary>
  public static CardLayout? Placement(uint? columns, uint? rows) =>
    columns is null && rows is null ? null : new CardLayout { Columns = columns ?? 0, Rows = rows ?? 0 };

  public static Metadata Metadata(string label, string? id = null) => new()
  {
    Identifier = string.IsNullOrEmpty(id) ? string.Join('.', Words().Split(label).Where(word => word.Length > 0).Select(word => word.ToLowerInvariant())) : id,
    Label = label,
  };

  public static string Of(DataExpression value) => value switch
  {
    { Label.Length: > 0 } => value.Label,
    { KindCase: DataExpression.KindOneofCase.Stream } => value.Stream.Field,
    { KindCase: DataExpression.KindOneofCase.Record } => value.Record.Field,
    { KindCase: DataExpression.KindOneofCase.Transform } => Of(value.Transform.Input),
    { KindCase: DataExpression.KindOneofCase.Aggregate } => Of(value.Aggregate.Input),
    _ => "Value",
  };

  [GeneratedRegex(@"[^\p{L}\p{N}]+")]
  private static partial Regex Words();
}
