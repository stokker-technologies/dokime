/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using Dokime.Templates;
using Dokime;
using Dokime.Documents;
using Google.Protobuf;

var input = Expressions.Field("scan", "temperature");
var sampled = input.At("status");
var bounded = sampled.WithinS(0.5);
var sampledRoundtrip = DataExpression.Parser.ParseFrom(bounded.ToByteArray());
if (sampled.Transform.At.HasWithinS || sampledRoundtrip.Transform.At.WithinS != 0.5 ||
    sampledRoundtrip.Transform.At.RecordType != "status" || !sampled.Detail("event").Transform.Input.Equals(sampled))
  throw new InvalidOperationException("Telemetry at Record: Preserve the Record and Optional Tolerance");
var band = new ReferenceBand { Center = new DataExpression { Parameter = "target" }, Tolerance = new DataExpression { Parameter = "tolerance" } };
var surface = new Contour
{
  Label = "Temperature Map",
  Id = "temperature.map",
  X = Expressions.Field("scan", "position_x"),
  Y = [new Dokime.Documents.Trace(Expressions.Field("scan", "position_y")) { Z = input * 2 - 1 }],
  Reduction = Reduction.Mean,
  Render = ContourRender.Bands,
  ReferenceBands = [band],
};
var section = new Dokime.Documents.Section("Map") { Cards = [surface] };
Dokime.Document document = new Dokime.Documents.Document("Scan") { Sections = [section] };
input.Stream.Field = "changed";
var decoded = Dokime.Document.Parser.ParseFrom(document.ToByteArray());
if (decoded.Metadata.Identifier != "scan" || decoded.Sections[0].Metadata.Identifier != "map" ||
    decoded.Sections[0].Cards[0].Plot.Metadata.Identifier != "temperature.map" ||
    decoded.Sections[0].Cards[0].Plot.Traces.Count != 1 ||
    decoded.Sections[0].Cards[0].Plot.Traces[0].Y.Stream.Field != "position_y" ||
    decoded.Sections[0].Cards[0].Plot.Traces[0].Z.Arithmetic.Left.Arithmetic.Left.Stream.Field != "temperature" ||
    decoded.Sections[0].Cards[0].Plot.Traces[0].Z.Arithmetic.Operator != ArithmeticOperator.Subtract ||
    (input - input.Median()).Arithmetic.Right.Aggregate.Kind != Aggregate.Median ||
    decoded.Sections[0].Cards[0].Plot.Render != ContourRender.Bands ||
    decoded.Sections[0].Cards[0].Plot.ReferenceBands[0].Tolerance.Parameter != "tolerance")
  throw new InvalidOperationException("canonical contour operands were not copied");

var playback = new Grid(Expressions.Field("scan", "row"), Expressions.Field("scan", "column"), Expressions.Field("scan", "timestamp"))
{
  Rows = [new GridAxisEntry { Key = "sensor", Label = "Sensor" }],
  Columns = [new GridAxisEntry { Key = "site", Label = "Site" }],
};
Dokime.Plot grid = new Dokime.Documents.GridChart { Y = [Expressions.Field("scan", "value")], Grid = playback, Reduction = Reduction.Max };
if (grid.Grid.Frame.Stream.Field != "timestamp" || grid.Reduction != Reduction.Max || grid.Metadata.Label != "value")
  throw new InvalidOperationException("canonical grid bindings differ");
Parameter voltage = new Number("voltage", "Voltage") { Unit = "V", Default = 230.0, Minimum = 0.0, Maximum = 300.0 };
Parameter count = new Count("samples", "Samples") { Default = ulong.MaxValue };
Parameter flag = new Flag("enabled", "Enabled") { Default = true };
Parameter sweep = new Sweep("load", "Load", [80.0, 100.0]);
Parameter ladder = new Numbers("steps", "Steps", [10.0, 20.0]) { MinimumItems = 1, MaximumItems = 8 };
Parameter open = new Number("open", "Open");
var decodedParameter = Parameter.Parser.ParseFrom(voltage.ToByteArray());
if (decodedParameter.Min != 0.0 || decodedParameter.Max != 300.0 || decodedParameter.Expression.Literal.Number != 230.0 || decodedParameter.Unit != "V" ||
    count.Expression.Literal.UnsignedInteger != ulong.MaxValue || !flag.Expression.Literal.Boolean ||
    !sweep.Expansion.Cartesian || sweep.Expression.Array.Values.Count != 2 ||
    ladder.Expression.Literal.List.Values[1].Number != 20.0 || ladder.MinItems != 1 || ladder.MaxItems != 8 ||
    open.HasMin || open.HasMax || open.Expression is not null)
  throw new InvalidOperationException("Parameters: Restore Types, Expansion and Bounds");
var line = new TimeSeries { Label = "Voltage", Id = "voltage", Unit = "V", Columns = 6, Y = [Expressions.Field("samples", "voltage")] };
var cards = new Dokime.Documents.Section("Values") { Cards = [line, new Records { Id = "records" }] }.ToMessage().Cards;
if (cards[0].Plot.Traces.Count != 1 || cards[0].Layout.Columns != 6 || cards[0].Metadata.Identifier != "voltage" ||
    cards[1].Evidence != EvidenceCard.Records || cards[1].Metadata.Identifier != "records")
  throw new InvalidOperationException("Cards: Preserve Their Owned Plot, Layout and Evidence Kind");
var trio = new Dokime.Documents.Layout { Widths = [1, 1, 1], Cards = [new Records { Id = "notes" }, new Text("Log", "Quiet."), new Traceability()] };
var supply = new Dokime.Documents.Layout { Widths = [2, 1], Columns = 8, Cards = [line with { Rows = 2 }, new Dokime.Documents.Summary(), trio] };
var arranged = Dokime.Card.Parser.ParseFrom(supply.ToCard().ToByteArray());
if (!arranged.Arrangement.Widths.SequenceEqual([2u, 1u]) || arranged.Layout.Columns != 8 || arranged.Arrangement.Cards[0].Layout.Rows != 2 ||
    arranged.Arrangement.Cards[1].Layout is not null || arranged.Arrangement.Cards[2].Arrangement.Cards.Count != 3)
  throw new InvalidOperationException("Layouts: Preserve Widths, Spans and Nested Layouts");
var point = new Dokime.Documents.Section("Point") { Cards = [new Dokime.Documents.Summary()] };
var duplicated = new Dokime.Documents.Document("Report") { Sections = [new("Setup") { Cards = [new Dokime.Documents.Summary()] }, new("Results") { Sections = [point] }] };
var standardError = Console.Error;
var warnings = new StringWriter();
Console.SetError(warnings);
duplicated.ToMessage();
Console.SetError(standardError);
if (!warnings.ToString().Contains("\"Summary\" in Section \"Point\"") || !warnings.ToString().Contains("Section \"Setup\""))
  throw new InvalidOperationException("Documents: Warn About Cards Sharing an Identity");

var cells = new HeatStrip { Y = [Expressions.Field("scan", "value")], Cells = Expressions.Field("scan", "cell"), Facet = Expressions.Field("scan", "facet") };
if (cells.ToMessage().Reduction != Reduction.Last)
  throw new InvalidOperationException("Heat Strip: Preserve the Default Reducer");
foreach (var reduction in new[] { Reduction.Last, Reduction.Max, Reduction.Mean, Reduction.Count })
{
  var roundtrip = Dokime.Plot.Parser.ParseFrom((cells with
  {
    Reduction = reduction
  }).ToMessage().ToByteArray());
  if (roundtrip.Kind != PlotKind.HeatStrip || roundtrip.Cell.Stream.Field != "cell" ||
      roundtrip.Facet.Stream.Field != "facet" || roundtrip.Reduction != reduction || roundtrip.Traces.Count != 1)
    throw new InvalidOperationException("Heat Strip: Preserve the Serialized Bindings and Reducer");
}

Console.WriteLine("7 builder tests passed");
