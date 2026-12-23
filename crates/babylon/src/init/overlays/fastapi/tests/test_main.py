from fastapi.testclient import TestClient

from PROJECT_MODULE.main import app

client = TestClient(app)


def test_the_root_greets() -> None:
    response = client.get("/")

    assert response.status_code == 200
    assert response.json() == {"message": "Hello World"}
